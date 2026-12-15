"""Synthetic and pinned public corpus for a read-only Windows HC4 pilot."""
import gzip
import hashlib
import io
import json
from pathlib import Path
import random
import shutil
import subprocess
import sys
import tarfile

PACK_REF = "b448700dc366276c70436598a613c72d7d56208b"


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def delta(len_bytes):
    rng = random.Random(4086)
    data = bytearray(rng.randbytes(64 * 1024))
    blocks = []
    for i in range(len_bytes // len(data)):
        for j in range(5):
            data[(i * 7919 + j * 327) % len(data)] = i % 256
        blocks.append(bytes(data))
    return b"".join(blocks)


def generate(root, reference, sdk, official):
    root.mkdir()
    rng = random.Random(4086)
    (root / "01-delta.запись").write_bytes(delta(4 * 1024 * 1024))
    media = gzip.compress(rng.randbytes(8 * 1024 * 1024), compresslevel=3, mtime=0)
    (root / "02-media.gz").write_bytes(media)
    many = root / "03-many-raw"
    many.mkdir()
    rng = random.Random(736654)
    for n in range(24):
        (many / f"{n:02d}.raw").write_bytes(rng.randbytes(256 * 1024))
    real = root / "04-real-mixed"
    real.mkdir()
    tracked = ["src", "media", "docs", "scripts", "desktop/src", "README.md", "Cargo.lock"]
    archive = subprocess.check_output(
        ["git", "-C", str(reference), "archive", PACK_REF, *tracked], timeout=30
    )
    with tarfile.open(fileobj=io.BytesIO(archive)) as git_tree:
        git_tree.extractall(real, filter="data")
    shutil.copyfile(sdk, real / "00-lzma-sdk.7z")
    shutil.copyfile(official, real / "01-7za-x64.exe")
    (real / "пустая папка").mkdir()
    (real / "пустой.dat").write_bytes(b"")


def manifest(root):
    if root.is_file():
        return {root.name: (root.stat().st_size, digest(root))}
    return {
        p.relative_to(root).as_posix(): ("dir",) if p.is_dir() else (p.stat().st_size, digest(p))
        for p in root.rglob("*")
    }


def verify(source, extraction):
    want = manifest(source)
    if {p.name for p in extraction.iterdir()} != {source.name}:
        raise ValueError("unexpected extraction root entries")
    got = manifest(extraction / source.name)
    if got != want:
        raise ValueError("decoded paths, directories, lengths, or SHA-256 differ")
    return {
        "files": sum(len(e) == 2 for e in want.values()),
        "input_bytes": sum(e[0] for e in want.values() if len(e) == 2),
        "manifest_sha256": hashlib.sha256(json.dumps(want, sort_keys=True).encode()).hexdigest(),
    }


if __name__ == "__main__":
    action, *argv = sys.argv[1:]
    if action == "generate":
        generate(*map(Path, argv))
    elif action == "verify":
        print(json.dumps(verify(*map(Path, argv))))
    else:
        raise ValueError(action)
