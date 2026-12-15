"""Generate and independently verify the deterministic 7,000-file plain TAR fixture."""
import hashlib
import json
import os
import random
import sys
import tarfile
from pathlib import Path


def sha(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def generate(root):
    (root / "архив" / "пустая").mkdir(parents=True)
    rand = random.Random(93811)
    for index in range(7000):
        folder = root / f"folder-{index // 150:02d}"
        folder.mkdir(exist_ok=True)
        data = (b"log line transacted OK " + str(index).encode()) * 12 if index % 7 == 0 else (
            rand.randbytes(80 + index % 203)
        )
        (folder / f"{index:05d}.txt").write_bytes(data)
    for p in [root, *root.rglob("*")]:
        os.utime(p, (1725400000, 1725400000))


def manifest(root):
    return {p.relative_to(root).as_posix(): None if p.is_dir() else [p.stat().st_size, sha(p)]
            for p in root.rglob("*")}


def verify(root, archive, actual):
    wanted = manifest(root)
    assert manifest(actual) == wanted, "extracted paths, sizes or hashes differ"
    with tarfile.open(archive, "r:") as reader:
        assert {m.name[len(root.name)+1:]:
                None if m.isdir() else [m.size, hashlib.file_digest(reader.extractfile(m), "sha256").hexdigest()]
                for m in reader if m.name != root.name} == wanted, "independent TAR read differs"
    print(json.dumps({"files": 7000, "bytes": archive.stat().st_size, "sha256": sha(archive),
                      "independent_tar_member_headers_and_sha256": True, "pack_extraction_sha256": True}))


if __name__ == "__main__":
    action, path, *args = sys.argv[1:]
    if action == "generate":
        generate(Path(path))
    elif action == "verify":
        verify(Path(path), *map(Path, args))
    else:
        raise ValueError(action)
