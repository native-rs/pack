"""Pack .32 zero-member experiment; deterministic fixtures only, no real user data."""
import ctypes
import hashlib
import itertools
import json
import os
from pathlib import Path
import platform
import random
import statistics
import subprocess
import sys
import tempfile


def sha(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def manifest(root):
    return {f.relative_to(root).as_posix(): sha(f) if f.is_file() else "DIR"
            for f in sorted(root.rglob("*"))}


def run(cmd, cwd):
    return subprocess.run(cmd, check=True, timeout=120, cwd=cwd,
                          stdout=subprocess.PIPE).stdout.decode("utf-8", "replace")


def pin_two_cpus():
    if os.name != "nt":
        cpus = sorted(os.sched_getaffinity(0))[:2]
        assert len(cpus) == 2
        os.sched_setaffinity(0, cpus)
        return cpus
    from ctypes import wintypes
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    mask_t = ctypes.c_size_t
    kernel.GetCurrentProcess.restype = wintypes.HANDLE
    kernel.GetProcessAffinityMask.argtypes = [wintypes.HANDLE, ctypes.POINTER(mask_t),
                                                ctypes.POINTER(mask_t)]
    kernel.SetProcessAffinityMask.argtypes = [wintypes.HANDLE, mask_t]
    active, system = mask_t(), mask_t()
    proc = kernel.GetCurrentProcess()
    if not kernel.GetProcessAffinityMask(proc, ctypes.byref(active), ctypes.byref(system)):
        raise ctypes.WinError(ctypes.get_last_error())
    cpus = [i for i in range(8 * ctypes.sizeof(mask_t)) if active.value & (1 << i)][:2]
    assert len(cpus) == 2
    if not kernel.SetProcessAffinityMask(proc, sum(1 << i for i in cpus)):
        raise ctypes.WinError(ctypes.get_last_error())
    return cpus


def timed(cmd, cwd):
    if os.name == "nt":
        from measure_windows import measure
        elapsed, rss, cpu, processes = measure(list(map(str, cmd)), cwd)
        # A Windows CLI may also own a console host. Retain the whole Job's
        # user+kernel CPU and peak sampled working set; report process counts.
        assert 1 <= processes <= 256 and rss > 0 and elapsed > 0
        return [elapsed, cpu, rss, processes]
    # Local validation uses a wait4 wrapper reporting wall ms, CPU ms, RSS KiB.
    return list(map(float, run([str(Path(sys.argv[5]).resolve()), *cmd], cwd).split())) + [1]


def generate(name, root):
    rng = random.Random(878124913)
    for i in range(1024 if name in ("tiny", "control", "alternate") else 260):
        folder = root / f"Пакет №{i % 16:02d}" if name in ("tiny", "control") else root
        folder.mkdir(parents=True, exist_ok=True)
        empty = {"tiny": i % 31 == 0, "control": False, "alternate": i % 2 == 0,
                 "sparse": i not in (0, 129, 259), "zeros": True,
                 "edge": i in (0, 1, 127, 128, 255, 259)}[name]
        data = f'<invoice id="{i}" quantity="{i % 34}" total="{i * 329}"/>'.encode()
        file = folder / f"Накладная-{i:04d}—東京.xml"
        file.write_bytes(b"" if empty else data + rng.randbytes(i % 173))
    for file in sorted(root.rglob("*"), reverse=True) + [root]:
        os.utime(file, (1688414660, 1688414660))


def validate(work, arc, label, tools, expected, sizes):
    seven = tools["7zip"]
    run([seven, "t", "-bso0", "-bsp0", arc], work)
    listing = run([seven, "l", "-ba", "-slt", "-sccUTF-8", arc], work)
    paths = [line[7:].replace(chr(92), "/") for line in listing.splitlines()
             if line.startswith("Path = ")]
    lengths = [int(line[7:]) for line in listing.splitlines() if line.startswith("Size = ")]
    assert len(paths) == len(sizes) == len(lengths) and dict(zip(paths, lengths)) == sizes
    if label != "7zip":
        assert paths == list(sizes), "Pack changed input order"
    for decoder in (tools if label == "candidate" else ["candidate"]):
        with tempfile.TemporaryDirectory(dir=work) as tmp:
            out = Path(tmp) / "out"
            cmd = ([seven, "x", "-y", "-bso0", "-bsp0", f"-o{out}", arc]
                   if decoder == "7zip" else [tools[decoder], "extract", arc, out])
            run(cmd, work)
            assert manifest(out) == expected, (label, decoder, "manifest mismatch")


def benchmark(name, work, tools):
    src = work / "src"
    src.mkdir()
    generate(name, src / "data")
    expected = manifest(src)
    sizes = {f.relative_to(src).as_posix(): f.stat().st_size if f.is_file() else 0
             for f in sorted(src.rglob("*"))}
    rows, hashes = [], {}
    for trial, order in enumerate(itertools.permutations(tools)):
        for label in order:
            arc = work / "out.7z"
            args = (["a", "-mx=1", "-m0=lzma2:d=1m:mf=hc4", "-mmt=2", "-t7z", "-bso0", "-bsp0"]
                    if label == "7zip" else ["create"])
            if trial == 0:
                print(name, label, 'checking archive', flush=True)
            values = timed([tools[label], *args, arc, "data"], src)
            rows.append([label, trial, values + [arc.stat().st_size]])
            digest = sha(arc)
            assert hashes.setdefault(label, digest) == digest, (label, "nondeterministic")
            if trial == 0:
                validate(work, arc, label, tools, expected, sizes)
            arc.unlink()
    assert manifest(src) == expected
    if name == "control":
        assert hashes["base"] == hashes["candidate"], "non-empty control changed"
    medians = {tool: [round(statistics.median(col), 3) for col in
                      zip(*(v for label, _, v in rows if label == tool))] for tool in tools}
    print(name, "PASS", json.dumps(medians), flush=True)
    assert medians["candidate"][4] <= medians["base"][4], "larger archive"
    return dict(manifest_sha=hashlib.sha256(json.dumps(expected).encode()).hexdigest(),
                hashes=hashes, medians=medians, rows=rows)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Python assertions must be enabled")
    tools = dict(zip(("base", "candidate", "7zip"), map(lambda p: Path(p).resolve(), sys.argv[1:4])))
    output = Path(sys.argv[4]).resolve()
    report = dict(cpus=pin_two_cpus(), host=platform.platform(), records={},
                  fields=["wall_ms", "cpu_ms", "peak_tree_working_set_KiB", "job_processes", "bytes"],
                  binaries={k: sha(v) for k, v in tools.items()})
    assert report["binaries"]["base"] != report["binaries"]["candidate"]
    if os.name == "nt":
        assert report["binaries"]["7zip"] == "dd3757f31c97e33776f2590317d4fb12f2da075db3dbb1e3f94d0f2a01d84ffa"
    print("Order of metrics:", report["fields"], flush=True)
    for case in ("tiny", "control", "sparse", "zeros", "edge", "alternate"):
        with tempfile.TemporaryDirectory() as temp:
            report["records"][case] = benchmark(case, Path(temp), tools)
            output.write_text(json.dumps(report, indent=2), encoding="utf-8")
