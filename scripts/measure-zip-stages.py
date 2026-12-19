"""Reproducible Windows A/B/C benchmark of the actual extraction processes; no dependencies."""
import ast
import argparse
import ctypes
import hashlib
import itertools
import json
import random
import statistics
import subprocess
import tempfile
import time
import zipfile
from ctypes import wintypes
from pathlib import Path


class Counters(ctypes.Structure):
    _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD)] + [
        (k, ctypes.c_size_t) for k in (
            "PeakWorkingSetSize", "WorkingSetSize", "QuotaPeakPagedPoolUsage",
            "QuotaPagedPoolUsage", "QuotaPeakNonPagedPoolUsage", "QuotaNonPagedPoolUsage",
            "PagefileUsage", "PeakPagefileUsage",
        )
    ]


def metrics(process):
    handle = wintypes.HANDLE(int(process._handle))
    times = (wintypes.FILETIME * 4)()
    get_times = ctypes.windll.kernel32.GetProcessTimes
    get_times.argtypes = [wintypes.HANDLE] + [ctypes.POINTER(wintypes.FILETIME)] * 4
    if not get_times(handle, *(ctypes.byref(t) for t in times)):
        raise ctypes.WinError()
    cpu_ms = sum((t.dwHighDateTime << 32) + t.dwLowDateTime for t in times[2:]) / 10000
    counters = Counters(); counters.cb = ctypes.sizeof(counters)
    get_memory = ctypes.windll.psapi.GetProcessMemoryInfo
    if not get_memory(handle, ctypes.byref(counters), counters.cb):
        raise ctypes.WinError()
    return cpu_ms, counters.PeakWorkingSetSize / 1024


def digest(rows):
    h = hashlib.sha256()
    for name, value in sorted(rows):
        h.update(name.encode("utf-8") + b"\0" + value)
    return h.hexdigest()


def fixture(root, name, count, rng):
    path = root / (name + ".zip"); rows = []
    with zipfile.ZipFile(path, "w") as archive:
        for i in range(count):
            member = f"group{i%16:02d}/entry{i:04d}.bin"
            if name == "tiny":
                body = f'<row id="{i}">Small enterprise report</row>'.encode() * 6
            elif name == "mixed":
                body = rng.randbytes(128 * 1024) if i % 4 == 0 else rng.randbytes(4096) * 32
            else:
                body = rng.randbytes(12 * 1024 * 1024)
            info = zipfile.ZipInfo(member, (2020, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_STORED if name == "large" or i % 7 == 0 else zipfile.ZIP_DEFLATED
            archive.writestr(info, body)
            rows.append((member, hashlib.sha256(body).digest()))
    return dict(count=count, bytes=path.stat().st_size, sha=hashlib.sha256(path.read_bytes()).hexdigest(), tree=digest(rows))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("old", "new", "seven", "json"):
        parser.add_argument("--" + key, required=True, type=Path)
    opt = parser.parse_args()
    binaries = {"old": opt.old.resolve(), "new": opt.new.resolve(), "seven": opt.seven.resolve()}
    data = {"rounds": [], "executables": {k: {"sha": hashlib.sha256(p.read_bytes()).hexdigest()} for k, p in binaries.items()}}
    data["seven_banner"] = subprocess.check_output([binaries["seven"], "i"], text=True).splitlines()[1:4]
    print("7-Zip:", " ".join(data["seven_banner"]), flush=True)
    with tempfile.TemporaryDirectory(prefix="pack-bounded-zip-flush-") as work:
        root = Path(work); rng = random.Random(3012)
        data["fixtures"] = {name: fixture(root, name, n, rng) for name, n in (("tiny", 1500), ("mixed", 80), ("large", 1))}
        for i, order in enumerate([tuple(binaries)] + list(itertools.permutations(binaries))):
            for name, expected in data["fixtures"].items():
                archive = root / (name + ".zip")
                for label in order:
                    with tempfile.TemporaryDirectory(dir=root) as temp:
                        out = Path(temp) / "out"
                        args = ["x", "-y", "-bso0", "-bsp0", "-o" + str(out), archive] if label == "seven" else ["extract", archive, out]
                        start = time.perf_counter_ns()
                        phases = None
                        with subprocess.Popen([binaries[label], *args], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE) as child:
                            _, err = child.communicate()
                            if child.returncode != 0:
                                raise RuntimeError(f"{label} failed on {name}")
                            wall = (time.perf_counter_ns() - start) / 1e6
                            cpu, peak = metrics(child)
                        if label == "new":
                            lines = [t for t in err.decode("utf-8", "replace").splitlines() if t.startswith("PHASE ")]
                            assert len(lines) == 1, lines
                            fields = "total preflight ensure_parent create_tmp copy_and_decode sync_data persist_noclobber close_output zip_local_header".split()
                            phases = dict(zip(fields, ast.literal_eval(lines[0][6:]), strict=True))
                        rows = [(p.relative_to(out).as_posix(), hashlib.sha256(p.read_bytes()).digest()) for p in out.rglob("*") if p.is_file()]
                        if len(rows) != expected["count"] or digest(rows) != expected["tree"]:
                            raise RuntimeError(f"{label} output differs on {name}")
                        data["rounds"].append(dict(round=i, workload=name, binary=label, wall_ms=wall, cpu_ms=cpu, peak_kib=peak, phases=phases))
            print(f"Completed round {i}/6", flush=True)
    opt.json.write_text(json.dumps(data, indent=2), encoding="utf-8")
    for workload in data["fixtures"]:
        for label in binaries:
            sample = [r for r in data["rounds"] if r["round"] and r["workload"] == workload and r["binary"] == label]
            print(workload, label, *(round(statistics.median(r[k] for r in sample), 1) for k in ("wall_ms", "cpu_ms", "peak_kib")))
        grouped = {label: [r for r in data["rounds"] if r["round"] and r["workload"] == workload and r["binary"] == label] for label in binaries}
        ratios = [n["wall_ms"]/o["wall_ms"] for o, n in zip(grouped["old"], grouped["new"], strict=True)]
        p = [r["phases"] for r in grouped["new"]]
        print("PHASE_MEDIAN", workload, json.dumps({k:round(statistics.median(t[k] for t in p),2) for k in p[0]}))
        shares = [t["sync_data"] / t["total"] for t in p]
        print("SYNC_SHARE", workload, round(statistics.median(shares)*100,2))
        print("paired", workload, "wins", sum(x<1 for x in ratios), "/", len(ratios), "median ratio", round(statistics.median(ratios),3))



if __name__ == "__main__":
    main()
