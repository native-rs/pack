#!/usr/bin/env python3
"""Measure baseline and candidate Pack 7z creation against official 7-Zip, sha-check both decoders."""
import argparse, gzip, hashlib, json, os, platform, random, shutil, statistics, subprocess, tempfile, time
from pathlib import Path

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("--baseline", type=Path, required=True)
p.add_argument("--candidate", type=Path, required=True)
p.add_argument("--seven", type=Path, required=True)
p.add_argument("--timer", type=Path, help="Optional Linux pack-audit-timer to record child max RSS.")
p.add_argument("--tmp", type=Path, default=None)
p.add_argument("--runs", type=int, default=3)
p.add_argument("--warmups", type=int, default=1)
p.add_argument("--cpus", type=int, default=4)
p.add_argument("--datasets", default="small,mixed")
p.add_argument("--output", type=Path, default=Path("pack-seven-acceptance.json"))
p.add_argument("--candidate-profile", choices=["default","internal-experiment"], default="default")
p.add_argument("--max-sustained-mixed-regression", type=float, default=None, help="Fail only when even the best candidate exceeds the slowest baseline by this factor.")
p.add_argument("--candidate-only", action="store_true", help=argparse.SUPPRESS)
p.add_argument("--size-budget-percent", type=float, default=None, help="Fail if median candidate archive exceeds baseline by this percent.")
p.add_argument("--minimum-mixed-speedup", type=float, default=None, help="Fail if mixed creation ratio baseline time / candidate time is smaller.")
args = p.parse_args()
assert args.runs > 0 and args.warmups >= 0 and args.cpus > 0, "Invalid repeat or CPU settings."
baseline, candidate, seven = map(str, (args.baseline.resolve(), args.candidate.resolve(), args.seven.resolve()))
timer = str(args.timer.resolve()) if args.timer else ""
affinity = None
if hasattr(os, "sched_getaffinity"):
    affinity = sorted(os.sched_getaffinity(0))[:args.cpus]
    os.sched_setaffinity(0, affinity)
elif os.name == "nt":
    import ctypes
    from ctypes import wintypes
    size_t = ctypes.c_size_t
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.GetCurrentProcess.restype = wintypes.HANDLE
    kernel.GetProcessAffinityMask.argtypes = [wintypes.HANDLE, ctypes.POINTER(size_t), ctypes.POINTER(size_t)]
    kernel.SetProcessAffinityMask.argtypes = [wintypes.HANDLE, size_t]
    current, system = size_t(), size_t()
    process = kernel.GetCurrentProcess()
    if not kernel.GetProcessAffinityMask(process, ctypes.byref(current), ctypes.byref(system)):
        raise ctypes.WinError(ctypes.get_last_error())
    affinity = [b for b in range(ctypes.sizeof(size_t)*8) if current.value & (1<<b)][:args.cpus]
    if not kernel.SetProcessAffinityMask(process, sum(1<<b for b in affinity)):
        raise ctypes.WinError(ctypes.get_last_error())

def run(cmd, cwd, timed=False):
    if timed and os.name == "nt":
        from measure_windows import measure
        return measure(cmd, cwd)
    if timer and timed:
        p = subprocess.run([timer,*cmd],cwd=cwd, stdin=subprocess.DEVNULL, capture_output=True,text=True)
        if p.returncode:
            raise RuntimeError(f"{cmd[0]} returned {p.returncode}\n{p.stderr}")
        elapsed, rss, *cpu = p.stdout.split()
        return float(elapsed), int(rss), float(cpu[0]) if cpu else None, 1
    start = time.perf_counter_ns()
    p = subprocess.run(cmd,cwd=cwd,stdin=subprocess.DEVNULL,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
    elapsed = (time.perf_counter_ns()-start)/1e6
    if p.returncode:
        raise RuntimeError(f"{cmd[0]} returned {p.returncode}\n{p.stderr.decode(errors='replace')}")
    return elapsed, None, None, None

def hash_file(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()

def file_manifest(root):
    return {f.relative_to(root).as_posix(): (f.stat().st_size, hash_file(f)) for f in sorted(root.rglob("*")) if f.is_file()}

def dataset(root, name, rng):
    def write(label, data):
        file = root/label
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(data)
        os.utime(file,(1700000000,1700000000))
    if name == "small":
        # Identical generator and random stream to the initial Pack 0.3.1 audit.
        for i in range(2048):
            line = f"[2026-12-15 12:00:00][info] worker={i%8} status=accepted record={i:05d}\n".encode()
            write(f"service-{i//128:02d}/event-{i:05d}.log", rng.randbytes(1024)+(line*80)[:3072])
    elif name == "mixed":
        text = b'{"transport":"file","status":"complete","persistent":true,"checksum":"valid","operation":162,"file_count":35}\n'
        for i in range(32):
            prefix = rng.randbytes(16*1024)
            write(f"logs/part-{i:03d}.jsonl", (prefix+text*8000)[:512*1024])
        write("media/cache.gz", gzip.compress(rng.randbytes(12*1024*1024), compresslevel=1, mtime=0))
        write("blobs/model.bin", rng.randbytes(20*1024*1024))
        large = b''.join(rng.randbytes(48*1024) + (text*2000)[:208*1024] for _ in range(96))
        write("reports/export.dat", large)
    elif name == "delta":
        # High cross-chunk repetition, adversarial to choosing independent LZMA2 blocks.
        # 512 KiB repeats across all chunk boundaries; old profile dictionary is 1 MiB.
        nested = rng.randbytes(512*1024)
        write("repeated.blob", nested*48)
    else:
        raise ValueError(f"Unknown dataset {name}")
    return file_manifest(root.parent)

report = {"environment":{"os":platform.platform(),"arch":platform.machine(),"python":platform.python_version(),
          "cpus":affinity,"timer":bool(timer),"runs":args.runs,"warmups":args.warmups,
          "memory_scope":("5 ms sampled sum of live process-tree working sets, shared pages may be double-counted; "
                          "single process also uses OS peak working set") if os.name == "nt" else "OS child peak RSS (single process)",
          "cpu_scope":"Windows Job Object lifetime user+kernel" if os.name == "nt" else "Linux wait4 user+system time"},
          "candidate_profile":args.candidate_profile,
          "tools":{k:hash_file(Path(v)) for k,v in [("baseline",baseline),("candidate",candidate),("7-Zip",seven)]},
          "7-Zip_version":next(x for x in subprocess.check_output([seven],text=True).splitlines() if x.strip()),
          "workloads":{},"samples":[],"summary":[]}
tools = [("candidate",candidate)] if args.candidate_only else [("baseline",baseline),("candidate",candidate),("7-Zip",seven)]
with tempfile.TemporaryDirectory(dir=args.tmp,prefix="pack-seven-") as workdir:
    work = Path(workdir)
    selected = args.datasets.split(",")
    rng = random.Random(20261215)
    for name in sorted(set(selected),key=["small","mixed","delta"].index):
        # Advance the audit seed for a selective run without storing omitted data.
        if name == "mixed" and "small" not in selected:
            for _ in range(2048): rng.randbytes(1024)
        fixture = work/"source"; fixture.mkdir()
        expected = dataset(fixture/"fixture",name,rng)
        report["workloads"][name] = {
            "files":len(expected),"input_bytes":sum(size for size,_ in expected.values()),
            "manifest_sha256":hashlib.sha256(json.dumps(expected,sort_keys=True).encode()).hexdigest()}
        for i in range(-args.warmups,args.runs):
            order = tools[i%len(tools):] + tools[:i%len(tools)]
            for label, exe in order:
                archive = work/"verify.7z"
                create_cmd = ([exe,"a","-t7z","-mx=1",f"-mmt={args.cpus}","-bso0","-bsp0","-bse2",str(archive),"fixture"]
                              if label=="7-Zip" else [exe,"create",str(archive),"fixture"])
                elapsed,rss,cpu,nprocs = run(create_cmd,fixture,timed=True)
                size,digest = archive.stat().st_size,hash_file(archive)
                dst = work/"x"
                run([seven,"x","-y","-bso0","-bsp0","-bse2",f"-o{dst}",str(archive)],work)
                assert file_manifest(dst) == expected, (name,label,"7-Zip content mismatch")
                shutil.rmtree(dst)
                run([candidate,"extract",str(archive),str(dst)],work)
                assert file_manifest(dst) == expected, (name,label,"Pack content mismatch")
                shutil.rmtree(dst)
                archive.unlink()
                turn = "warmup" if i < 0 else str(i+1)
                print(f"{name} {label} {turn}: {elapsed:.1f} ms, {size:,} bytes, CPU {cpu} ms, RSS KiB {rss}, processes {nprocs}",flush=True)
                if i>=0:
                    report["samples"].append(dict(dataset=name,tool=label,run=i+1,ms=elapsed,max_rss_kb=rss,cpu_ms=cpu,total_processes=nprocs,archive_bytes=size,archive_sha256=digest))
            args.output.write_text(json.dumps(report,indent=2))
        shutil.rmtree(fixture)
        for label,_ in tools:
            row = [r for r in report["samples"] if r["dataset"]==name and r["tool"]==label]
            def mid(attr):
                values = [r[attr] for r in row if r[attr] is not None]
                return statistics.median(values) if values else None
            report["summary"].append(dict(dataset=name,tool=label,median_ms=mid("ms"),min_ms=min(r["ms"] for r in row),
                                          max_ms=max(r["ms"] for r in row),median_archive_bytes=mid("archive_bytes"),
                                          median_max_rss_kb=mid("max_rss_kb"),median_cpu_ms=mid("cpu_ms")))
report["comparison_with_7zip"] = {}
for name in selected:
    rows = {r["tool"]:r for r in report["summary"] if r["dataset"] == name}
    if "7-Zip" not in rows:
        continue
    a,b = rows["candidate"],rows["7-Zip"]
    report["comparison_with_7zip"][name] = {
        k: a[k]/b[k] if a[k] is not None and b[k] else None
        for k in ("median_ms","median_cpu_ms","median_max_rss_kb")
    }
args.output.write_text(json.dumps(report,indent=2))
print(json.dumps(report["summary"],indent=2))
for name in selected:
    rows = {r["tool"]:r for r in report["summary"] if r["dataset"]==name}
    if "baseline" not in rows:
        continue
    a,b = rows["baseline"],rows["candidate"]
    size_delta = 100*(b["median_archive_bytes"]/a["median_archive_bytes"]-1)
    speedup = a["median_ms"]/b["median_ms"]
    print(f"{name}: {speedup:.3f}x speedup; {size_delta:+.3f}% size")
    if args.size_budget_percent is not None and size_delta > args.size_budget_percent:
        raise SystemExit(f"{name}: exceeds archive size budget")
    if args.minimum_mixed_speedup is not None and name == "mixed" and speedup < args.minimum_mixed_speedup:
        raise SystemExit(f"{name}: misses required speedup")


    if (args.max_sustained_mixed_regression is not None and name == "mixed" and args.runs >= 3
            and b["min_ms"] > a["max_ms"] * args.max_sustained_mixed_regression):
        raise SystemExit("mixed: sustained regression exceeds noise margin")
