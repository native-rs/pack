from copy import deepcopy
from unittest import TestCase
from pathlib import Path
from tempfile import TemporaryDirectory
import json

import promote

BASE = Path(__file__).parent
M = json.loads((BASE / "v0.3.4.json").read_bytes())


class Stub:
    def __init__(self):
        self.writes = []
        self.new = None
        self.existing = None
        self.bad_digest = False
        self.live = False
        self.raced_tag = False

    def get(self, sub, maybe=False):
        if sub == "releases/latest":
            return self.new if self.live else dict(tag_name=M["expected_previous_latest"],
                                                  draft=False, prerelease=False, id=1)
        if sub.startswith("commits/"):
            return dict(sha=M["expected_previous_commit"] if sub.endswith(M["expected_previous_latest"]) else M["release_commit"])
        if sub.startswith("git/ref/tags/"):
            return {"ref":"unexpected"} if self.raced_tag else None
        if sub.startswith("releases/"):
            return deepcopy(self.new)
        raise AssertionError(sub)

    def json(self, sub, method, data):
        self.writes.append(method)
        if method == "POST":
            self.new = dict(data, id=2, assets=[])
        else:
            assert sub == "releases/2" and data == {"draft":False,"prerelease":False,"make_latest":"true"}
            self.new.update(data)
            self.live = True
        return deepcopy(self.new)

    def prior(self, _tag):
        return self.existing

    def upload(self, release_id, name, data):
        assert release_id == 2
        self.writes.append("asset")
        spec=M["assets"][name]
        a=dict(name=name,state="uploaded",size=spec["bytes"],digest="sha256:" + ("wrong" if self.bad_digest else spec["sha256"]))
        self.new["assets"].append(a)
        return a


def stub_files():
    return {name: b"." * spec["bytes"] for name,spec in M["assets"].items()}


class TestPublish(TestCase):
    def test_existing_draft_or_public_calls_no_write(self):
        for state in [True, False]:
            g=Stub()
            g.existing={"draft":state}
            with self.assertRaisesRegex(ValueError, "Existing tag or release"):
                promote.publish(g,M,"notes",stub_files())
            self.assertEqual(g.writes, [])

    def test_existing_tag_calls_no_write(self):
        g=Stub()
        g.raced_tag=True
        with self.assertRaisesRegex(ValueError, "Existing tag or release"):
            promote.publish(g,M,"notes",stub_files())
        self.assertEqual(g.writes, [])

    def test_bad_digest_cannot_activate(self):
        g=Stub()
        g.bad_digest=True
        with self.assertRaisesRegex(ValueError, "uploaded bytes not verified"):
            promote.publish(g,M,"notes",stub_files())
        self.assertTrue(g.new["draft"])
        self.assertNotIn("PATCH",g.writes)

    def test_one_draft_and_regular_latest(self):
        g=Stub()
        msg=promote.publish(g,M,"notes",stub_files())
        self.assertIn("Latest",msg)
        self.assertEqual(g.writes,["POST","asset","asset","PATCH"])
        self.assertFalse(g.new["draft"])
        self.assertFalse(g.new["prerelease"])


class TestMarker(TestCase):
    def binding(self, mode):
        before="1"*40
        after="2"*40
        tag=M["tag"]
        path=f"distribution/pack/promotions/{tag}.md"
        with TemporaryDirectory() as d:
            root=Path(d)
            (root/"promotions").mkdir()
            (root/(tag+".json")).write_text(json.dumps(M))
            (root/(tag+".notes.md")).write_text("Notes")
            marker={"schema":1,"tag":tag,"reviewed_main":before,
                    "manifest_sha256":promote.hashbytes((root/(tag+".json")).read_bytes()),
                    "notes_sha256":promote.hashbytes(b"Notes")}
            if mode=="wrong-base":
                marker["reviewed_main"]="3"*40
            if mode=="wrong-notes":
                marker["notes_sha256"]="0"*64
            (root/"promotions"/(tag+".md")).write_text(json.dumps(marker))

            def git(*args):
                if args[0]=="diff":
                    if mode=="two-files":
                        return f"A\0{path}\0A\0unrelated.md\0"
                    return f"{'M' if mode=='existing' else 'A'}\0{path}\0"
                if args[0]=="merge-base":
                    return ""
                if args[0]=="show":
                    return M["release_tree"]
                raise AssertionError(args)
            return promote.binding(before,after,git,root)

    def test_exact_new_marker_only(self):
        manifest,_=self.binding("good")
        self.assertEqual(manifest["tag"], M["tag"])

    def test_existing_or_mixed_or_wrong_binding(self):
        for mode in ("existing","two-files","wrong-base","wrong-notes"):
            with self.subTest(mode=mode), self.assertRaises(ValueError):
                self.binding(mode)
