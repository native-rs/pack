"""Generate and independently verify original deterministic ZIP fixture bytes."""
import hashlib
import json
import random
import struct
import sys
import zipfile
import zlib
from pathlib import Path


def sha(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def png(rand, width, height):
    header = struct.pack(">2I5B", width, height, 8, 2, 0, 0, 0)
    pixels = b"".join(b"\0" + rand.randbytes(width * 3) for _ in range(height))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(
        b"IDAT", zlib.compress(pixels, 1)
    ) + chunk(b"IEND", b"")


def generate(root, mode):
    rand = random.Random(93811)
    (root / "архив" / "пустая").mkdir(parents=True)
    for index in range(248):
        folder = root / f"set-{index // 81:02d}"
        folder.mkdir(exist_ok=True)
        if mode == "mixed" and index % 3 == 0:
            data = rand.randbytes(40000) + b"session: status=committed checksum=verified\n" * 3000
            name = f"{index:05d}.log"
        else:
            data = png(rand, 320, 192)
            name = f"{index:05d}.png"
        (folder / name).write_bytes(data)
    # This valid PNG is >4 MiB, so it remains on the existing single-file path.
    (root / "set-01" / "00999-large.png").write_bytes(png(rand, 1600, 1000))


def expected(root):
    entries = [(root.name + "/", None)]
    for p in root.rglob("*"):
        member = root.name + "/" + p.relative_to(root).as_posix()
        entries.append((member + "/", None) if p.is_dir() else (member, sha(p)))
    return sorted(entries)


def verify(root, archive, mode, extracted):
    wanted = expected(root)
    assert expected(extracted) == wanted, "Pack extraction changed paths, sizes, or hashes"
    with zipfile.ZipFile(archive) as reader:
        assert reader.namelist() == [name for name, _ in wanted], "unexpected member order or names"
        methods = {"stored": 0, "deflate": 0}
        for name, digest in wanted:
            if digest is not None:
                with reader.open(name) as member:
                    assert hashlib.file_digest(member, "sha256").hexdigest() == digest
                kind = reader.getinfo(name).compress_type
                assert kind in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)
                methods["stored" if kind == zipfile.ZIP_STORED else "deflate"] += 1
        assert methods["deflate"] == (83 if mode == "mixed" else 0)
        assert sum(methods.values()) == 249
    print(json.dumps({"files": 249, "sha256": sha(archive), "bytes": archive.stat().st_size,
                      "methods": methods, "independent_zip_crc_paths_sha256": True,
                      "pack_extraction_sha256": True}))


if __name__ == "__main__":
    action, path, mode, *args = sys.argv[1:]
    assert mode in ("stored", "mixed")
    if action == "generate":
        generate(Path(path), mode)
    elif action == "verify":
        archive, extracted = map(Path, args)
        verify(Path(path), archive, mode, extracted)
    else:
        raise ValueError(action)
