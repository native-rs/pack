"""Generate deterministic 7z datasets and compare their decoded paths, sizes and SHA-256."""
import hashlib
import json
from pathlib import Path
import random
import sys


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def generate(root, group):
    rng = random.Random(4086)
    (root / "пустая").mkdir(parents=True)
    (root / "пустой.dat").write_bytes(b"")
    if group == "tiny":
        for i in range(2048):
            line = f"2026-12-15 12:00:00 INFO id={i:05d} name=case batch=04086\n".encode()
            (root / f"Log-{i:04d} из архива.txt").write_bytes(rng.randbytes(1024) + (line * 100)[:3072])
    elif group == "cross4m":
        # Eight 4 MiB blocks, enough data to fill multiple workers' input queues.
        for i in range(32):
            line = f"component={i%8:04d} type=log event=packet id={i:06d} valid=true\n".encode()
            (root / f"session-{i:03d}.txt").write_bytes(rng.randbytes(2048) + (line * 22000)[:1048576-2048])
    elif group == "oversized":
        # >4 MiB stays on the existing single-file path.
        line = b"structured-oversize packet=4042 codec=copy flag=0123456789\n"
        (root / "report-big.txt").write_bytes((rng.randbytes(12 * 1024) + line * 768) * 112)
    else:
        raise ValueError(group)


def manifest(root):
    return {p.relative_to(root).as_posix(): ("dir",) if p.is_dir() else (p.stat().st_size, digest(p))
            for p in root.rglob("*")}


def verify(source, extraction):
    want = manifest(source)
    if {p.name for p in extraction.iterdir()} != {source.name}:
        raise ValueError("the extraction root contains unexpected members")
    got = manifest(extraction / source.name)
    if got != want:
        raise ValueError("decoded paths, directories, lengths or SHA-256 differ")
    return {"files": sum(len(e) == 2 for e in want.values()),
            "input_bytes": sum(e[0] for e in want.values() if len(e) == 2),
            "manifest_sha256": hashlib.sha256(json.dumps(want, sort_keys=True).encode()).hexdigest()}


if __name__ == "__main__":
    action, path, value = sys.argv[1:]
    if action == "generate":
        generate(Path(path), value)
    elif action == "verify":
        print(json.dumps(verify(Path(path), Path(value))))
    else:
        raise ValueError(action)
