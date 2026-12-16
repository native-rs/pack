"""Read-only preflight for the sole Pack 0.3.3 asset that Hub 0.6.6 understands.

Use the SHA-256 from the trusted Windows release-build receipt when downloading
or publishing. This checks exact bytes and SDK identity, not install or signature.
"""

import argparse
import hashlib
import json
from pathlib import Path
import re
import struct
import sys

FOOTER = struct.Struct("<QI32s8s")
MAGIC = b"NATIVE\x01\x00"


def unique_fields(pairs):
    obj = {}
    for key, value in pairs:
        if key in obj:
            raise ValueError(f"duplicate manifest key: {key!r}")
        obj[key] = value
    return obj


def verify(asset, version, expected):
    canonical = f"Pack-Preview-Setup-{version}-x64.exe"
    if asset.name != canonical:
        raise ValueError(f"expected only {canonical}; no Stable alias")
    if not re.fullmatch(r"[0-9a-f]{64}", expected):
        raise ValueError("a trusted lowercase SHA-256 is required")
    with asset.open("rb") as stream:
        size = stream.seek(0, 2)
        if not (FOOTER.size < size <= 512 * 1024 * 1024):
            raise ValueError("installer size outside Hub's bounds")
        stream.seek(0)
        if stream.read(2) != b"MZ":
            raise ValueError("not a Windows executable")
        stream.seek(0x3C)
        pe = struct.unpack("<I", stream.read(4))[0]
        if not 64 <= pe < size - FOOTER.size - 6:
            raise ValueError("invalid PE header offset")
        stream.seek(pe)
        if stream.read(6) != b"PE\x00\x00\x64\x86":
            raise ValueError("installer PE is not Windows x64")
        stream.seek(-FOOTER.size, 2)
        payload_bytes, manifest_bytes, inner, magic = FOOTER.unpack(stream.read(FOOTER.size))
        start = size - FOOTER.size - manifest_bytes - payload_bytes
        if (magic != MAGIC or not (0 < manifest_bytes <= 4 * 1024 * 1024)
                or payload_bytes == 0 or start <= pe + 6):
            raise ValueError("missing or invalid Hub-compatible SDK footer")
        stream.seek(start)
        digest = hashlib.sha256()
        left = payload_bytes
        while left:
            chunk = stream.read(min(left, 65536))
            if not chunk:
                raise ValueError("truncated payload")
            digest.update(chunk)
            left -= len(chunk)
        encoded = stream.read(manifest_bytes)
        digest.update(encoded)
        if len(encoded) != manifest_bytes or digest.digest() != inner:
            raise ValueError("wrong internal payload and manifest digest")
        obj = json.loads(encoded, object_pairs_hook=unique_fields)
        # The SDK packer serializes empty defaults even when the project
        # does not declare them. Reject other fields/effects including links.
        if isinstance(obj, dict):
            for field in ("unregister", "files"):
                if obj.get(field) == []:
                    obj.pop(field)
        identity = {
            "id": "native.pack", "name": "Pack", "version": version,
            "summary": "Архиватор", "exe": "Pack.exe", "dir": r"native\Pack Preview",
            "arp": "native.Pack.Preview_is1", "display": "Pack Preview",
            "register": ["--native-register"], "obsolete": ["WebView2Loader.dll"],
        }
        if obj != identity:
            raise ValueError("manifest is not the unchanged Pack Preview family recipe")
        stream.seek(0)
        sha = hashlib.file_digest(stream, "sha256").hexdigest()
        if sha != expected:
            raise ValueError("installer is not the expected verified Windows artifact")
    return {"name": canonical, "size": size, "digest": "sha256:" + sha, "manifest": obj}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("asset", type=Path)
    parser.add_argument("--version", choices=["0.3.2", "0.3.3"], default="0.3.3")
    parser.add_argument("--sha256", required=True)
    args = parser.parse_args()
    try:
        # ASCII JSON avoids Windows console encoding issues; text is escaped.
        print(json.dumps(verify(args.asset, args.version, args.sha256)))
        return 0
    except (OSError, ValueError, struct.error) as error:
        print(f"BLOCK: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
