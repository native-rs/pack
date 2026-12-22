"""One Windows runner, identical trees and archives, balanced order, off-clock SHA checks."""
import hashlib
import json
import os
from pathlib import Path
import platform
import random
import shutil
import statistics
import subprocess as sp
import sys
import tempfile
from win_job_metrics import measured

OLD, MAIN, NEW, SEVEN, REPO, OUT = map(lambda x: Path(x).resolve(), sys.argv[1:])
EXES = {"stable": OLD, "main": MAIN, "candidate": NEW, "7zip": SEVEN}
THREADS = min(os.cpu_count() or 1, 8)
ROWS = []
SEVEN_VERSION = sp.check_output([SEVEN, "i"], text=True).strip().splitlines()[0]

def manifest(tree):
    result = {}
    for f in sorted(tree.rglob("*")):
        name = f.relative_to(tree).as_posix()
        if f.is_file():
            with f.open("rb") as stream:
                result[name] = hashlib.file_digest(stream, "sha256").hexdigest()
        else:
            result[name] = None
    return result

def verify(path, expected):
    if set(path.parent.iterdir()) != {path}:
        raise RuntimeError(f"unexpected archive roots in {path.parent}")
    got = manifest(path)
    if got != expected:
        diffs = sorted(k for k in set(got) | set(expected) if (k not in got or k not in expected or got[k] != expected[k]))
        raise RuntimeError(f"round-trip mismatch: {diffs[:10]}")

def fixtures(root, name):
    src = root / "input"
    src.mkdir()
    (src / "empty-dir").mkdir()
    (src / "пустой.txt").touch()
    if name == "source":
        # Actual Pack sources from the pinned baseline, nested and repeated 16x.
        for n in range(16):
            for sub in ("src", "tests", "desktop/src"):
                shutil.copytree(REPO / sub, src / str(n) / sub, dirs_exist_ok=True)
    else:
        rng = random.Random(3906)
        (src / "packed.bin").write_bytes(rng.randbytes(12 * 1024**2))
        chunk = rng.randbytes(1024) + (b"native pack, paragraph and sparse text. " * 96)
        (src / "repeat.txt").write_bytes(chunk * (16 * 1024**2 // len(chunk)))
    return manifest(root / "input")

def cmd(who, op, archive, dest, fmt):
    if who != "7zip":
        return ([EXES[who], "create", archive, "input"] if op == "create"
                else [EXES[who], "extract", archive, dest])
    flags = ["-y", "-bd", "-bb0", "-bso0", f"-mmt={THREADS}"]
    if op == "extract":
        return [SEVEN, "x", *flags, f"-o{dest}", archive]
    method = ["-mm=Deflate", "-mx=5"] if fmt == "zip" else ["-m0=LZMA2:d=1m", "-mx=1", "-ms=4m"]
    return [SEVEN, "a", *flags, f"-t{fmt}", *method, archive, "input"]

def raw(args, cwd):
    sp.run([str(x) for x in args], cwd=cwd, stdout=sp.DEVNULL, check=True, timeout=120)

def run_case(root, name, fmt, expected):
    ref = root / f"reference.{fmt}"
    warm = root / "readback"
    raw(cmd("7zip", "create", ref, None, fmt), root)
    for op in ("create", "extract"):
        for rnd in range(-1, 4):
            order = list(EXES)
            start = (rnd + 1) % len(order)
            for who in order[start:] + order[:start]:
                archive, dest = (root / f"out.{fmt}" if op == "create" else ref), root / "out-dir"
                metrics = measured(cmd(who, op, archive, dest, fmt), root)
                if op == "create":
                    # Independent decoder validates every emitted archive; Pack also reads reference archives.
                    raw(cmd("7zip" if who != "7zip" else "candidate", "extract", archive, warm, fmt), root)
                    verify(warm / "input", expected)
                    shutil.rmtree(warm)
                else:
                    verify(dest / "input", expected)
                    shutil.rmtree(dest)
                if rnd >= 0:
                    ROWS.append(dict(case=name, format=fmt, operation=op, tool=who, round=rnd,
                                     archive_bytes=archive.stat().st_size, **metrics))
                if op == "create":
                    archive.unlink()
    ref.unlink()

def main():
    OUT.mkdir(parents=True, exist_ok=True)
    fixtures_info = {}
    for case in ("source", "large"):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            tree = fixtures(root, case)
            fixtures_info[case] = {"files": sum(x is not None for x in tree.values()),
                "tree_sha256": hashlib.sha256(json.dumps(tree, sort_keys=True).encode()).hexdigest()}
            for fmt in ("zip", "7z"):
                run_case(root, case, fmt, tree)
    report = {"os": platform.platform(), "runner_image": os.getenv("ImageVersion"),
              "logical_cpu": os.cpu_count(), "7zip": SEVEN_VERSION, "fixtures": fixtures_info,
              "candidate_sha": os.getenv("PACK_CANDIDATE_SHA"), "raw": ROWS}
    (OUT / "raw.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    keys = sorted({(x["case"], x["format"], x["operation"], x["tool"]) for x in ROWS})
    lines = ["|Case|Format|Op|Tool|Wall ms|CPU ms|Peak commit MiB|Archive bytes|",
             "|---|---|---|---|---:|---:|---:|---:|"]
    for key in keys:
        samples = [r for r in ROWS if tuple(r[k] for k in ("case","format","operation","tool")) == key]
        nums = [statistics.median(r[k] for r in samples) for k in ("wall_ms","cpu_ms","peak_commit_mib","archive_bytes")]
        lines.append("|" + "|".join([*key, *(f"{v:.2f}" for v in nums)]) + "|")
    (OUT / "medians.md").write_text("\n".join(lines)+"\n", encoding="utf-8")
    print("\n".join(lines))

if __name__ == "__main__":
    main()
