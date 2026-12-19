"""Opt-in and release state machine. HTTP writes live only in the guarded main-push job."""
import hashlib
import json
import os
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path


ORG = "native-rs/pack"
BASE = "https://api.github.com/repos/" + ORG
TAG = re.compile(r"v(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)")
SHA = re.compile(r"[0-9a-f]{40}")
DIGEST = re.compile(r"[0-9a-f]{64}")
ROOT = Path("distribution/pack")


def check(ok, text):
    if not ok:
        raise ValueError(text)


def hashbytes(b):
    return hashlib.sha256(b).hexdigest()


def read_json(path):
    check(not path.is_symlink() and path.is_file(), "not a regular local file")
    return json.loads(path.read_bytes())


def binding(before, after, git, root=ROOT):
    check(bool(SHA.fullmatch(before)) and bool(SHA.fullmatch(after)) and before != after, "invalid push identity")
    diff = git("diff","--name-status","--no-renames","-z",before,after,"--").split("\0")
    check(len(diff) == 3 and diff[0] == "A" and diff[2] == "", "Only one newly added marker may change in a publishing push")
    match = re.fullmatch(r"distribution/pack/promotions/(v[0-9.]+)\.md",diff[1])
    check(match is not None and TAG.fullmatch(match[1]), "unexpected marker")
    tag = match[1]
    marker = read_json(root / "promotions" / (tag+".md"))
    check(set(marker) == {"schema","tag","reviewed_main","manifest_sha256","notes_sha256"}
          and marker["schema"] == 1 and marker["tag"] == tag and marker["reviewed_main"] == before, "invalid opt-in marker")
    for field in ("manifest_sha256","notes_sha256"):
        check(isinstance(marker[field],str) and DIGEST.fullmatch(marker[field]), "invalid marker digest")
    mf, nf = root / (tag+".json"), root / (tag+".notes.md")
    m = read_json(mf)
    check(not nf.is_symlink() and nf.is_file() and hashbytes(nf.read_bytes()) == marker["notes_sha256"] and
          hashbytes(mf.read_bytes()) == marker["manifest_sha256"], "reviewed manifest/notes changed")
    notes = nf.read_text(encoding="utf-8").strip()
    check(0 < len(notes) < 20000 and m["tag"] == tag and TAG.fullmatch(tag) and
          m["tag"] == "v" + m["version"] and TAG.fullmatch(m["expected_previous_latest"]) and
          SHA.fullmatch(m["expected_previous_commit"]) and SHA.fullmatch(m["release_commit"]) and
          SHA.fullmatch(m["release_tree"]), "bad release identity")
    git("merge-base","--is-ancestor",m["release_commit"],before)
    check(git("show","-s","--format=%T",m["release_commit"]).strip() == m["release_tree"], "wrong release tree")
    return m,notes


def validated_files(m, folder):
    names = {f"{app}-Preview-Setup-{m['version']}-x64.exe{ext}" for app in ("Pack",) for ext in ("",".sha256")}
    check(not folder.is_symlink() and folder.is_dir() and names == set(m["assets"]) and
          names == {a.name for a in folder.iterdir()}, "release must contain exactly two known files")
    data = {}
    for name in sorted(names):
        p = folder / name
        spec = m["assets"][name]
        check(not p.is_symlink() and p.is_file() and 0 < spec["bytes"] == p.stat().st_size <= 64*1024**2,
              "wrong size/type: "+name)
        b = p.read_bytes()
        check(hashbytes(b) == spec["sha256"], "wrong bytes: "+name)
        if name.endswith(".exe"):
            check(b.startswith(b"MZ"), "not an executable")
        data[name] = b
    for name in data:
        if name.endswith(".exe"):
            check(data[name+".sha256"].decode("ascii").splitlines() == [hashbytes(data[name])+"  "+name],
                  "invalid sidecar: "+name)
    return data


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self,*args,**kwargs):
        return None


class Github:
    def __init__(self):
        self.open = urllib.request.build_opener(NoRedirect()).open
        self.token = os.environ["GH_TOKEN"]

    def http(self,url, method="GET", data=None, maybe=False, content_type="application/json"):
        parsed=urllib.parse.urlsplit(url)
        check(parsed.scheme=="https" and parsed.netloc in ("api.github.com","uploads.github.com") and
              parsed.path.startswith("/repos/native-rs/pack/"), "noncanonical API destination")
        req=urllib.request.Request(url,method=method,data=data,headers={"Authorization":"Bearer "+self.token,
                "Accept":"application/vnd.github+json","User-Agent":"native-pack-promotion",
                "X-GitHub-Api-Version":"2022-11-28","Content-Type":content_type})
        try:
            with self.open(req,timeout=90) as r:
                check(200<=r.status<300,"unexpected HTTP response")
                return json.load(r)
        except urllib.error.HTTPError as e:
            if maybe and e.code == 404:
                return None
            raise RuntimeError(f"GitHub {method} {parsed.path}: HTTP {e.code}; inspect before retrying") from None

    def get(self, suffix, maybe=False):
        return self.http(BASE+"/"+suffix,maybe=maybe)

    def json(self, suffix, method, obj):
        return self.http(BASE+"/"+suffix,method,json.dumps(obj).encode())

    def upload(self, release_id, name, data):
        return self.http(f"https://uploads.github.com/repos/{ORG}/releases/{int(release_id)}/assets?"+
                         urllib.parse.urlencode({"name":name}),"POST",data,content_type="application/octet-stream")

    def prior(self, tag):
        # GET /tags may not return a named draft. The write job can see drafts in this repo.
        r=self.get("releases/tags/"+tag, True)
        if r is not None:
            return r
        for page in range(1,21):
            entries=self.get(f"releases?per_page=100&page={page}")
            matches=[r for r in entries if r["tag_name"]==tag]
            check(len(matches)<=1,"duplicate release")
            if matches:
                return matches[0]
            if len(entries)<100:
                return None
        raise ValueError("unbounded release history; manual review required")


def previous(g,m):
    r=g.get("releases/latest")
    check(r["tag_name"]==m["expected_previous_latest"] and not r["draft"] and not r["prerelease"] and
          g.get("commits/"+r["tag_name"])["sha"]==m["expected_previous_commit"], "previous Pack Latest changed; stop")
    return r["id"]


def assets(r,m):
    names=[a["name"] for a in r["assets"]]
    check(len(names)==2 and set(names)==set(m["assets"]),"extra, missing or duplicate asset")
    for a in r["assets"]:
        spec=m["assets"][a["name"]]
        check(a["state"]=="uploaded" and a["size"]==spec["bytes"] and a["digest"]=="sha256:"+spec["sha256"],
              "server digest/size mismatch: "+a["name"])


def check_meta(r,m,title,notes,is_draft):
    check(r["tag_name"] == m["tag"] and r["target_commitish"] == m["release_commit"] and
          r["draft"] is is_draft and not r["prerelease"] and r["name"] == title and
          r["body"].replace("\r\n","\n").strip() == notes, "unexpected release metadata")


def publish(g,m,notes,files):
    tag=m["tag"]; title="Pack "+m["version"]
    previous_id=previous(g,m)
    check(g.get("commits/"+m["release_commit"])["sha"]==m["release_commit"],"missing target")
    check(g.prior(tag) is None and g.get("git/ref/tags/"+tag,True) is None,
          "Existing tag or release; do not touch it")
    draft=g.json("releases","POST",{"tag_name":tag,"target_commitish":m["release_commit"],"name":title,"body":notes,
                                    "draft":True,"prerelease":False,"make_latest":"false"})
    rid=draft["id"]
    check(isinstance(rid,int) and rid>0,"invalid new draft")
    check_meta(draft,m,title,notes,True)
    check(not draft["assets"],"new draft not empty")
    for name,data in sorted(files.items()):
        result=g.upload(rid,name,data)
        check(result["name"]==name and result["state"]=="uploaded" and result["size"]==len(data) and
              result["digest"]=="sha256:"+m["assets"][name]["sha256"], "uploaded bytes not verified; draft retained")
    own=g.get(f"releases/{rid}")
    check(own["id"]==rid,"draft identity changed")
    check_meta(own,m,title,notes,True);assets(own,m)
    check(previous(g,m)==previous_id,"Latest changed before publication; draft retained")
    tagref=g.get("git/ref/tags/"+tag,True)
    check(tagref is None or g.get("commits/"+tag)["sha"]==m["release_commit"],"target changed")
    live=g.json(f"releases/{rid}","PATCH",{"draft":False,"prerelease":False,"make_latest":"true"})
    check(live["id"]==rid,"wrong published ID")
    actual=g.get("releases/tags/"+tag)
    check(actual["id"]==rid and g.get("commits/"+tag)["sha"]==m["release_commit"],"wrong public tag")
    check_meta(actual,m,title,notes,False);assets(actual,m)
    check(g.get("releases/latest")["id"]==rid,"Release not Latest; stop and inspect, never replace assets")
    return "Published two verified assets as regular Pack Latest"


def run(argv):
    check(len(argv)==2 and argv[0] in {"verify-marker","publish"},"usage: COMMAND FOLDER")
    check(os.environ["GITHUB_EVENT_NAME"]=="push" and os.environ["GITHUB_REPOSITORY"]==ORG and
          os.environ["GITHUB_REF"]=="refs/heads/main","only native-rs/pack push on main")
    ev=read_json(Path(os.environ["GITHUB_EVENT_PATH"]))
    check(ev["repository"]["full_name"]==ORG and not ev.get("forced") and not ev.get("deleted") and
          ev["after"]==os.environ["GITHUB_SHA"] and ev["ref"]=="refs/heads/main","wrong push event")
    def git(*args):
        return subprocess.check_output(["git",*args],text=True)
    check(git("rev-parse","HEAD").strip()==ev["after"], "workflow checkout mismatch")
    m,notes=binding(ev["before"],ev["after"],git)
    if argv[0]=="verify-marker":
        print(m["tag"])
        return
    files=validated_files(m,Path(argv[1]))
    g=Github()
    check(g.get("commits/main")["sha"]==ev["after"],"main advanced; no write")
    print(publish(g,m,notes,files))


if __name__=="__main__":
    run(sys.argv[1:])
