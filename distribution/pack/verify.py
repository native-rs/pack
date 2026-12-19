"""Verify the approved Windows artifact and proof. This program never writes GitHub."""
import hashlib
import json
import re
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

from promote import TAG, SHA, DIGEST, validated_files

ROOT = "repos/native-rs/pack"
ACTIONS = ROOT + "/actions"
MENU = {"foreign-and-default-off", "explorer-open", "close-after-archive", "disable-restore-unregister"}


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def api(path):
    return json.loads(subprocess.check_output(["gh", "api", path]))


def verify_identity(m):
    require(m["schema"] == 1 and TAG.fullmatch(m["tag"]) and m["tag"] == "v" + m["version"] and
            SHA.fullmatch(m["release_commit"]) and SHA.fullmatch(m["release_tree"]) and
            SHA.fullmatch(m["source"]["commit"]) and DIGEST.fullmatch(m["payload_sha256"]) and
            m["source"]["repository"] == "native-rs/pack" and
            re.fullmatch(r"\.github/workflows/pack-(?:[0-9]+|candidate)-qa\.yml", m["source"]["workflow"]),
            "Wrong release or trusted producer identity")
    commit = api(f"{ROOT}/git/commits/{m['release_commit']}")
    require(commit["sha"] == m["release_commit"] and commit["tree"]["sha"] == m["release_tree"],
            "Wrong release source tree")
    diff = api(f"{ROOT}/compare/{m['release_commit']}...{m['source']['commit']}")
    filenames = [x["filename"] for x in diff["files"]]
    require(diff["merge_base_commit"]["commit"]["tree"]["sha"] == m["release_tree"] and
            set(filenames) == set(m["source"]["qa_only_paths"]) and len(filenames) == len(set(filenames)) and
            all(n == m["source"]["workflow"] or re.fullmatch(r"scripts/test-[a-z0-9-]+\.ps1", n) for n in filenames),
            "QA differs from the release tree outside the reviewed harness")


def proof(p, m):
    def part(z, name):
        info = z.getinfo(name)
        require(0 < info.file_size < 65536, "Wrong proof record size")
        return json.loads(z.read(info))

    def phases(row, expected):
        phases = row["checks"]
        require({x["phase"] for x in phases} == expected and len(phases) == len(expected) and
                all(x["result"] == "PASS" for x in phases), "Could not prove expected verification phases")

    with zipfile.ZipFile(p) as z:
        names = [entry.filename for entry in z.infolist()]
        require(len(names) <= 64 and len(set(names)) == len(names), "Duplicate or excessive proof members")
        records=m["source"]["records"]
        u = part(z, records["upgrade"])
        e = part(z, records["menu"])
        a = part(z, records["ui"])
        b = part(z, records["bridge"])
        require(u["source"] == e["sha"] == m["source"]["commit"] and u["run"] == e["run"] == str(m["source"]["run"]),
                "Wrong proof commit or run")
        require(a["BinarySha256"].lower() == b["BinarySha256"].lower() == m["payload_sha256"], "Wrong Windows EXE")
        require({x["Theme"] for x in a["Runs"]} == {"light","dark"} and len(a["Runs"]) == 2 and
                all(x["Filtered"] and x["FolderAndBack"] and x["InvalidOpenTest"] and x["NoClobber"] and
                    x["VerifiedFiles"] > 0 and x["Dpi"] > 0 for x in a["Runs"]), "Missing desktop interaction proof")
        previous=m["expected_previous_latest"][1:]
        version=m["version"]
        phases(u, {f"locked-official-{previous}-atomic-rollback", f"official-{previous}-to-{version}-in-place", "installed-window-and-typed-archive"})
        phases(e, MENU)


def artifact(src, listed, m, key, folder):
    pin = src[key]
    exact = [a for a in listed if a["id"] == pin["id"] and a["name"] == pin["name"]]
    require(len(exact) == 1, "Missing or ambiguous source artifact")
    live = exact[0]
    require(not live["expired"] and live["workflow_run"]["id"] == src["run"] and
            live["workflow_run"]["head_sha"] == src["commit"] and live["digest"] == "sha256:"+pin["sha256"] and
            live["size_in_bytes"] == pin["size"] and 0 < pin["size"] < 64*1024**2, "Wrong source artifact metadata")
    p = folder / (key+".zip")
    with p.open("xb") as f:
        subprocess.run(["gh","api",f"{ACTIONS}/artifacts/{int(pin['id'])}/zip"],stdout=f,check=True)
    require(p.stat().st_size == pin["size"] and sha(p.read_bytes()) == pin["sha256"], "Wrong artifact bytes")
    return p


def files(package, m, dest):
    exe=f"Pack-Preview-Setup-{m['version']}-x64.exe"
    expected = {exe,exe+".sha256"}
    require(set(m["assets"]) == expected, "Wrong Hub asset family")
    dest.mkdir(exist_ok=False)
    with zipfile.ZipFile(package) as z:
        entries = z.infolist()
        require(len(entries) == len(expected) and {e.filename for e in entries} == expected, "Unexpected archive member")
        for entry in entries:
            spec=m["assets"][entry.filename]
            require(not entry.is_dir() and entry.file_size == spec["bytes"] and
                    0 < entry.file_size < 64*1024**2, "Wrong asset size")
            data=z.read(entry)
            require(sha(data) == spec["sha256"], "Wrong asset SHA")
            with (dest/entry.filename).open("xb") as f:
                f.write(data)
    validated_files(m,dest)


def main():
    m=json.loads(Path(sys.argv[1]).read_bytes())
    dest=Path(sys.argv[2])
    verify_identity(m)
    src=m["source"]
    run=api(f"{ACTIONS}/runs/{int(src['run'])}")
    require(run["head_sha"] == src["commit"] and run["path"] == src["workflow"] and
            run["repository"]["full_name"] == run["head_repository"]["full_name"] == "native-rs/pack" and
            run["conclusion"] == "success" and run["event"] in {"push", "workflow_dispatch"}, "Wrong CI run")
    jobs=api(f"{ACTIONS}/runs/{int(src['run'])}/jobs?per_page=100")["jobs"]
    # Exact names are in the reviewed manifest to allow a different prior version next time.
    require(len(src["steps"]) == 3 and len(set(src["steps"])) == 3, "Wrong Windows evidence step list")
    require(any(j["conclusion"] == "success" and
        "windows-2025" in j["labels"] and set(src["steps"]) <= {s["name"] for s in j["steps"] if s["conclusion"] == "success"}
        for j in jobs), "No matching green Windows QA job")
    listed=api(f"{ACTIONS}/runs/{int(src['run'])}/artifacts?per_page=100")["artifacts"]
    previous=api(ROOT+"/releases/latest")
    require(previous["tag_name"] == m["expected_previous_latest"] and not previous["draft"] and not previous["prerelease"],
            "A different release is already Latest; review again")
    with tempfile.TemporaryDirectory() as d:
        folder=Path(d)
        proof(artifact(src,listed,m,"proof",folder),m)
        files(artifact(src,listed,m,"package",folder),m,dest)
    print("Verified exact Pack assets and Windows proof; no writes to GitHub.")


if __name__ == "__main__":
    main()
