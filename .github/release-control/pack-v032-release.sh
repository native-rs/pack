#!/usr/bin/env bash
set -euo pipefail

# Compiled/product commit and workflow commit are deliberately separate.
repo=native-rs/pack
repo_id=1492605713
source_sha=037454407110ba67fb784d1d1d0adb3ffedd2aaa
source_tree=d7b0b81f9724bc9f2ce53382124d6b2ce4124aa8
sdk_rev=464e45acd02f2d439414db23b2709c9f49af5260
build_head=9582e75789315a905e874404091ba4a136557e2e
build_run=49613131269
build_ref=release-build/pack-v0.3.2
build_path=.github/workflows/pack-v032-release-build.yml
tag=v0.3.2
asset=Pack-Preview-Setup-0.3.2-x64.exe
sidecar="$asset.sha256"
api="repos/$repo"
lock=.github/release-control/pack-v032-lock.json

[[ "${GITHUB_REPOSITORY:?}" == "$repo" && "${GITHUB_REPOSITORY_ID:?}" == "$repo_id" &&
   "${GITHUB_EVENT_NAME:?}" == push && "${RUNNER_ENVIRONMENT:?}" == github-hosted ]]
case "${GITHUB_REF:?}" in
  refs/heads/release-control/pack-v0.3.2-draft) stage=draft ;;
  refs/heads/release-control/pack-v0.3.2-publish) stage=publish ;;
  *) echo 'Unrecognized release stage' >&2; exit 1 ;;
esac

# Empty template is not executable. Verified bytes and the draft ID are supplied
# from the separate read-only build; not learned by looking up latest files.
jq -e --arg stage "$stage" '
  def posint: type == "number" and floor == . and . > 0;
  def sha: type == "string" and test("^[0-9a-f]{64}$");
  (keys == ["artifact_id","artifact_sha256","draft_release_id","evidence_id","evidence_sha256",
           "pack_exe_sha256","run_attempt","setup_sha256","setup_size","sidecar_sha256"]) and
  (.artifact_id | posint) and (.evidence_id | posint) and (.artifact_id != .evidence_id) and
  (.run_attempt | posint) and (.setup_size | posint) and (.setup_size <= 536870912) and
  ([.artifact_sha256,.evidence_sha256,.setup_sha256,.sidecar_sha256,.pack_exe_sha256] | all(sha)) and
  (if $stage == "draft" then .draft_release_id == 0 else .draft_release_id | posint end)
' "$lock" >/dev/null
artifact_id=$(jq -er .artifact_id "$lock")
evidence_id=$(jq -er .evidence_id "$lock")
artifact_sha=$(jq -er .artifact_sha256 "$lock")
evidence_sha=$(jq -er .evidence_sha256 "$lock")
setup_sha=$(jq -er .setup_sha256 "$lock")
sidecar_sha=$(jq -er .sidecar_sha256 "$lock")
pack_exe_sha=$(jq -er .pack_exe_sha256 "$lock")
setup_size=$(jq -er .setup_size "$lock")
attempt=$(jq -er .run_attempt "$lock")
reviewed_release_id=$(jq -er .draft_release_id "$lock")

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
check_live_main() {
  local tuples
  tuples=$(git ls-remote --refs origin refs/heads/main)
  [[ "$tuples" == "$source_sha"$'\trefs/heads/main' ]] || { echo 'Main no longer equals the exact reviewed source.' >&2; return 1; }
  [[ "$(git rev-parse "$source_sha^{tree}")" == "$source_tree" ]]
}
check_tag() {
  local tuples
  tuples=$(git ls-remote --refs origin "refs/tags/$tag") || return 1
  if [[ -z "$tuples" ]]; then return 44; fi
  [[ "$tuples" == "$source_sha"$'\trefs/tags/'"$tag" ]] || { echo 'Release tag exists but does not point directly to the exact source.' >&2; return 1; }
}

# First do every nonmutating provenance check. Fetch source from public origin,
# and read notes/test checker by immutable commits, not from editable CI inputs.
git fetch --no-tags origin refs/heads/main
check_live_main
[[ "$(git rev-parse "$source_sha:setup.json")" == f2f051c9120cf033ed20ac052bf596ae956351e9 ]]
git show "$source_sha:release-notes/$tag.md" > "$work/notes.md"
test -s "$work/notes.md"
! grep -F 'Pack-Setup-0.3.2-x64.exe' "$work/notes.md"
git show "$build_head:scripts/verify-pack-v032-package.py" > "$work/verify-package.py"

gh api "$api/actions/runs/$build_run" > "$work/run.json"
jq -e --arg sha "$build_head" --arg branch "$build_ref" --arg path "$build_path" \
      --argjson repo "$repo_id" --argjson run "$build_run" --argjson attempt "$attempt" '
   .id == $run and .repository.id == $repo and .head_repository.id == $repo and
   .head_sha == $sha and .head_branch == $branch and .event == "push" and .path == $path and
   .run_attempt == $attempt and .status == "completed" and .conclusion == "success"' "$work/run.json" >/dev/null

gh api "$api/actions/runs/$build_run/attempts/$attempt/jobs?per_page=100" > "$work/jobs.json"
jq -e --arg sha "$build_head" --argjson attempt "$attempt" '
  .total_count == 1 and (.jobs[0] | .name == "build" and .head_sha == $sha and
    .run_attempt == $attempt and .conclusion == "success" and
    ([.steps[] | select(.conclusion == "success") | .name] |
      (index("Verify five matched ZIP, 7z, TAR variants via independent readers") != null) and
      (index("Build and verify the actual standalone Rust desktop redesign") != null) and
      (index("Install those exact bytes on clean Windows and over official Pack 0.3.1") != null) and
      (index("Record artifact identity for separate publication review") != null)))' "$work/jobs.json" >/dev/null

get_zip() {
  local id=$1 expected_sha=$2 label=$3 file=$4 bytes
  gh api "$api/actions/artifacts/$id" > "$work/$file.metadata.json"
  jq -e --arg digest "sha256:$expected_sha" --arg label "$label" --arg branch "$build_ref" --arg head "$build_head" \
      --argjson run "$build_run" --argjson repo "$repo_id" --argjson id "$id" '
    .id == $id and .name == $label and .expired == false and .digest == $digest and
    (.size_in_bytes | type == "number" and . > 0 and . <= 536870912) and
    (.workflow_run | .id == $run and .head_sha == $head and .head_branch == $branch and
       .repository_id == $repo and .head_repository_id == $repo)' "$work/$file.metadata.json" >/dev/null
  bytes=$(jq -er .size_in_bytes "$work/$file.metadata.json")
  gh api "$api/actions/artifacts/$id/zip" > "$work/$file"
  [[ "$(wc -c < "$work/$file")" -eq "$bytes" ]]
  printf '%s  %s\n' "$expected_sha" "$work/$file" | sha256sum -c
}
get_zip "$artifact_id" "$artifact_sha" pack-0.3.2-v3-windows-x64-exact-main-build package.zip
get_zip "$evidence_id" "$evidence_sha" pack-0.3.2-v3-exact-main-build-evidence evidence.zip

# Avoid extracting arbitrary archive paths or ever executing Windows packages.
python3 - "$work" "$lock" "$asset" "$source_sha" "$source_tree" "$build_run" "$build_head" "$sdk_rev" "$repo_id" <<'PY'
import hashlib,json, pathlib,struct,sys,zipfile
work,lock,name,source,tree,run,workflow,sdk,repo_id=sys.argv[1:]
w=pathlib.Path(work); pinned=json.loads(pathlib.Path(lock).read_text()); files=[name,name+'.sha256']
sha=lambda b:hashlib.sha256(b).hexdigest()
with zipfile.ZipFile(w/'evidence.zip') as archive:
    listed=archive.namelist(); assert len(listed)==len(set(listed))
    assert archive.getinfo('release-build.json').file_size < 32768
    assert archive.getinfo('package-identity.json').file_size < 32768
    receipt=json.loads(archive.read('release-build.json')); identity=json.loads(archive.read('package-identity.json'))
    expected={'purpose':'release-designated-exact-production-source','publication_approved':False,'upload_to_public_releases':False,
        'commit':source,'tree':tree,'source_ref':'refs/heads/main','repository':'native-rs/pack','repository_id':repo_id,
        'ref':'refs/heads/release-build/pack-v0.3.2','workflow_ref':'refs/heads/release-build/pack-v0.3.2',
        'workflow_commit':workflow,'run_id':run,'run_attempt':str(pinned['run_attempt']),'sdk_rev':sdk,
        'exe_name':name,'size':pinned['setup_size'],'sha256':pinned['setup_sha256'],
        'pack_exe_sha256':pinned['pack_exe_sha256'],'sidecar_sha256':pinned['sidecar_sha256'],
        'expected_pack_arp':'native.Pack.Preview_is1'}
    for key,value in expected.items():
        assert receipt[key]==value, f'package provenance differs: {key}'
    assert identity['name']==name and identity['size']==pinned['setup_size'] and identity['digest']=='sha256:'+pinned['setup_sha256']
with zipfile.ZipFile(w/'package.zip') as archive:
    assert sorted(archive.namelist())==files
    assert archive.getinfo(name).file_size==pinned['setup_size']
    expected_sidecar=f'{pinned["setup_sha256"]}  {name}\n'.encode('ascii')
    assert archive.getinfo(files[1]).file_size==len(expected_sidecar)
    exe=archive.read(name); sidecar=archive.read(files[1]); assert sidecar==expected_sidecar
    assert sha(exe)==pinned['setup_sha256'] and sha(sidecar)==pinned['sidecar_sha256']
    (w/name).write_bytes(exe); (w/files[1]).write_bytes(sidecar)
(w/'verified-identity.json').write_text(json.dumps(identity))
PY
python3 "$work/verify-package.py" "$work/$asset" --sha256 "$setup_sha" > "$work/rechecked-identity.json"
jq -e --slurp 'length == 2 and .[0] == .[1]' "$work/verified-identity.json" "$work/rechecked-identity.json" >/dev/null
printf 'Verified exact main %s, Windows run %s, setup %s\n' "$source_sha" "$build_run" "$setup_sha"

find_release() {
  gh api --paginate "$api/releases?per_page=100" > "$work/release-pages.json"
  jq -es --arg tag "$tag" 'add | map(select(.tag_name == $tag)) | select(length <= 1)' "$work/release-pages.json" > "$work/release-list.json"
}
check_release_metadata() {
  local id=$1
  gh api "$api/releases/$id" > "$work/release.json"
  jq -e --arg tag "$tag" --arg title 'Pack 0.3.2' --rawfile notes "$work/notes.md" --argjson id "$id" '
     .id == $id and .tag_name == $tag and .name == $title and .prerelease == false and
     (.draft | type == "boolean") and ((.body | rtrimstr("\n")) == ($notes | rtrimstr("\n")))' "$work/release.json" >/dev/null
}
check_assets() {
  local id=$1 mode=$2
  gh api --paginate "$api/releases/$id/assets?per_page=100" > "$work/asset-pages.json"
  python3 - "$work" "$asset" "$mode" <<'PY'
import hashlib,json,pathlib,sys
p,name,mode=sys.argv[1:]; p=pathlib.Path(p); expected=set((name,name+'.sha256'))
source=(p/'asset-pages.json').read_text(); dec=json.JSONDecoder(); rows=[]
while source.strip():
    batch,offset=dec.raw_decode(source.lstrip()); assert isinstance(batch,list)
    rows.extend(batch); source=source.lstrip()[offset:]
known=set()
for row in rows:
    fname=row.get('name'); assert fname in expected and fname not in known, f'unexpected or duplicate asset: {fname!r}'
    local=p/fname
    with local.open('rb') as f: digest='sha256:'+hashlib.file_digest(f,'sha256').hexdigest()
    assert type(row.get('id')) is int and row['id']>0
    assert row.get('state')=='uploaded' and row.get('size')==local.stat().st_size and row.get('digest')==digest, f'asset bytes/metadata differ: {fname}'
    known.add(fname)
if mode=='complete': assert known==expected, 'canonical setup or checksum missing'
else:
    for fname in sorted(expected-known): print(fname)
PY
}
wait_assets() {
  local id=$1 t
  for t in 0 1 2 4 8; do
    if [[ "$t" != 0 ]]; then sleep "$t"; fi
    if check_assets "$id" complete; then return; fi
  done
  return 1
}

if [[ "$stage" == draft ]]; then
  check_live_main
  find_release
  id=$(jq -r '.[0].id // empty' "$work/release-list.json")
  if [[ -n "$id" ]]; then
    [[ "$id" =~ ^[1-9][0-9]*$ ]]
    check_release_metadata "$id"
    jq -e '.draft == true' "$work/release.json" >/dev/null
    # An existing draft from elsewhere must already have the exact tag first.
    check_tag
  else
    if check_tag; then :; else
      status=$?
      [[ "$status" == 44 ]]
      check_live_main
      if ! gh api --method POST "$api/git/refs" -f "ref=refs/tags/$tag" -f "sha=$source_sha" > "$work/created-tag.json"; then
        echo 'Tag create did not succeed; will only accept a readback of the exact approved tag.' >&2
      fi
      tagged=false
      for t in 0 1 2 4 8; do
        if [[ "$t" != 0 ]]; then sleep "$t"; fi
        if check_tag; then tagged=true; break; else [[ "$?" == 44 ]]; fi
      done
      [[ "$tagged" == true ]]
    fi
    check_live_main
    jq -n --arg tag "$tag" --arg title 'Pack 0.3.2' --arg ref "$source_sha" --rawfile notes "$work/notes.md" \
        '{tag_name:$tag,target_commitish:$ref,name:$title,body:$notes,draft:true,prerelease:false,make_latest:"false"}' > "$work/create.json"
    gh api --method POST "$api/releases" --input "$work/create.json" > "$work/created.json"
    id=$(jq -er 'select(.draft == true and .prerelease == false) | .id | select(type=="number" and .>0)' "$work/created.json")
    check_release_metadata "$id"
  fi
  check_tag
  check_assets "$id" partial > "$work/missing.txt"
  while IFS= read -r name; do
    [[ "$name" == "$asset" || "$name" == "$sidecar" ]]
    check_live_main
    check_tag
    # Upload only to the same exact draft release being checked, without clobbering.
    check_release_metadata "$id"
    jq -e '.draft == true' "$work/release.json" >/dev/null
    gh api --method POST --header 'Content-Type: application/octet-stream' \
      "https://uploads.github.com/repos/$repo/releases/$id/assets?name=$name" --input "$work/$name" > "$work/uploaded.json"
    jq -e --arg name "$name" '.name == $name and .state == "uploaded"' "$work/uploaded.json" >/dev/null
  done < "$work/missing.txt"
  wait_assets "$id"
  check_release_metadata "$id"
  jq -e '.draft == true' "$work/release.json" >/dev/null
  {
    echo '### Pack 0.3.2 draft verified, not published'
    echo "Draft ID: $id; exact tag: $tag -> $source_sha"
    echo "Installer SHA-256: $setup_sha"
    echo 'Promotion requires a separate reviewed publish-branch push with the matching draft ID.'
  } | tee -a "$GITHUB_STEP_SUMMARY"
  exit 0
fi

# The separate publish branch never creates tags, drafts or files. It only
# promotes one pinned, complete release. Retrying an already-published release
# reads it back and will never demote a different version to change Latest.
check_live_main
check_tag
check_release_metadata "$reviewed_release_id"
wait_assets "$reviewed_release_id"
if jq -e '.draft == true' "$work/release.json" >/dev/null; then
  check_live_main
  check_tag
  check_release_metadata "$reviewed_release_id"
  jq -e '.draft == true' "$work/release.json" >/dev/null
  jq -n '{draft:false,prerelease:false,make_latest:"true"}' > "$work/publish.json"
  gh api --method PATCH "$api/releases/$reviewed_release_id" --input "$work/publish.json" > "$work/promoted.json"
  jq -e --arg tag "$tag" --argjson id "$reviewed_release_id" \
      '.id == $id and .tag_name == $tag and .draft == false and .prerelease == false' "$work/promoted.json" >/dev/null
fi
public_ok=false
for t in 0 2 4 8 16; do
  if [[ "$t" != 0 ]]; then sleep "$t"; fi
  if curl -fsSL --max-time 25 -H 'Accept: application/vnd.github+json' "https://api.github.com/$api/releases/latest" > "$work/public-latest.json" &&
    jq -e --arg tag "$tag" --argjson id "$reviewed_release_id" \
       '.id == $id and .tag_name == $tag and .draft == false and .prerelease == false' "$work/public-latest.json" >/dev/null; then public_ok=true; break; fi
done
[[ "$public_ok" == true ]] || { echo 'Promotion may have succeeded but public Latest is not yet confirmed.' >&2; exit 1; }
wait_assets "$reviewed_release_id"
check_tag
for name in "$asset" "$sidecar"; do
  curl -fsSL --max-time 90 --retry 2 "https://github.com/$repo/releases/download/$tag/$name" > "$work/public-$name"
  cmp "$work/$name" "$work/public-$name"
done
{
  echo '### Pack 0.3.2 published and verified as regular Latest'
  echo "https://github.com/$repo/releases/tag/$tag"
  echo "Exact tag: $source_sha; installer SHA-256: $setup_sha"
} >> "$GITHUB_STEP_SUMMARY"
