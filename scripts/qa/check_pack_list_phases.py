#!/usr/bin/env python3
"""QA on a dedicated Windows runner. No installation, shell, or OS configuration changes."""

import argparse
import hashlib
import json
import math
import os
import platform
import statistics
import subprocess
import tempfile
import time
import zipfile
from pathlib import Path


ENTRIES = 40_000
MODES = ("cli", "parse", "format", "legacy", "locked", "buffered")
OUTPUTS = ("legacy", "locked", "buffered")


def sha(data):
    return hashlib.sha256(data).hexdigest()


def exe(directory, name):
    file = (directory / (name + (".exe" if os.name == "nt" else ""))).resolve(strict=True)
    if not file.is_file():
        raise ValueError(f"Not an executable path: {file}")
    return str(file)


def fixture(archive, mixed=False):
    # Match the previous 40k Windows pilot's byte generator for the timed fixture.
    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_STORED) as out:
        if mixed:
            entries = [("reports/", b""), ("reports/Копия résumé.txt", b"\x00\xff\n"),
                       ("empty.zero", b""), ("данные-漢字.bin", b"x" * 10_000)]
        else:
            entries = ((f"{index:05d}-archive-report.txt", None) for index in range(ENTRIES))
        for index, (label, data) in enumerate(entries):
            info = zipfile.ZipInfo(label, (2026, 12, 15, 12, 0, 0))
            if data is None:
                data = (label + "\n").encode() * (1 + index % 8)
            out.writestr(info, data)


def command(tools, mode, archive):
    if mode == "cli":
        return [tools["cli"], "list", str(archive)]
    return [tools["probe"], mode, str(archive)]


def invoke(tools, mode, archive, sink="pipe"):
    stdout = subprocess.PIPE if sink == "pipe" else subprocess.DEVNULL
    start = time.perf_counter_ns()
    run = subprocess.run(command(tools, mode, archive), stdout=stdout, stderr=subprocess.PIPE,
                         timeout=30, check=False)
    wall = (time.perf_counter_ns() - start) / 1_000_000
    if run.returncode:
        raise RuntimeError(f"{mode}/{sink} exited {run.returncode}: {run.stderr[-500:]!r}")
    metrics = {} if mode == "cli" else json.loads(run.stderr)
    return run.stdout, {"end_to_end_wall_ms": wall, **metrics}


def pipe_close(tools, mode, archive):
    with subprocess.Popen(command(tools, mode, archive), stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE) as child:
        try:
            # This ZIP yields >1 MiB. The driver consumes one line, then closes the reader.
            opened = child.stdout.readline(1024)
            child.stdout.close()
            code = child.wait(timeout=30)
            message = child.stderr.read()
        finally:
            if child.poll() is None:
                child.kill()
        panic = b"failed printing to stdout:" in message
        if not opened or code == 0 or not panic:
            raise RuntimeError(f"{mode} reader-close didn't reproduce original nonzero output failure: "
                               f"code={code}, stderr={message[-350:]!r}")
        return {"exit": code, "stdout_error_panic": panic}


def behavior(builds, main, unicode_archive):
    report = {}
    golden = {"many": invoke(builds["reference"], "cli", main)[0],
              "mixed": invoke(builds["reference"], "cli", unicode_archive)[0]}
    if golden["many"].count(b"\n") != ENTRIES or golden["mixed"].count(b"\n") != 4:
        raise ValueError("The published tool did not list the expected complete fixture")
    if not golden["mixed"].startswith("       —  reports/\n".encode()) or "漢字".encode() not in golden["mixed"]:
        raise ValueError("The byte fixture did not cover directories and Unicode")
    for variant, tools in builds.items():
        for mode in ("cli", *OUTPUTS):
            for dataset, archive in (("many", main), ("mixed", unicode_archive)):
                actual, _ = invoke(tools, mode, archive)
                if actual != golden[dataset]:
                    raise RuntimeError(f"Byte mismatch: {variant}/{mode}/{dataset}")
        close = {mode: pipe_close(tools, mode, main) for mode in ("cli", *OUTPUTS)}
        if any(outcome != close["cli"] for outcome in close.values()):
            raise ValueError(f"Reader-close behavior differs from original {variant} CLI: {close}")
        report[variant] = {"reader_close": close, "terminal_routing": "prototype bypasses buffer; not measured"}
    return golden, report


def percentile(values, proportion):
    ordered = sorted(values)
    return ordered[math.ceil(proportion * len(ordered)) - 1]


def stats(rows, keys):
    output = {}
    for key in keys:
        values = [row[key] for row in rows if row.get(key) is not None]
        if values:
            output[key] = {"median": statistics.median(values), "p95": percentile(values, .95)}
    return output


def benchmark(builds, archive, golden, repetitions):
    cases = [("cli", sink) for sink in ("pipe", "nul")]
    cases += [(mode, "pipe") for mode in ("parse", "format")]
    cases += [(mode, sink) for mode in OUTPUTS for sink in ("pipe", "nul")]
    raw = []
    # Alternating source order and rotating case order; first pass not counted.
    for pair in range(repetitions + 1):
        start = pair % len(cases)
        variants = ("reference", "candidate") if pair % 2 == 0 else ("candidate", "reference")
        for mode, sink in (*cases[start:], *cases[:start]):
            for variant in variants:
                data, metrics = invoke(builds[variant], mode, archive, sink)
                if mode != "cli" and metrics["entries"] != ENTRIES:
                    raise RuntimeError(f"{variant}/{mode} lost entries")
                if mode != "cli" and (metrics["parse_cpu_ms"] is None or metrics["parse_cpu_ms"] < 0):
                    raise RuntimeError(f"{variant}/{mode} has no valid Windows GetProcessTimes measurement")
                if mode not in ("cli", "parse") and (metrics["phase_cpu_ms"] is None or metrics["phase_cpu_ms"] < 0):
                    raise RuntimeError(f"{variant}/{mode} has no valid phase CPU measurement")
                if mode == "format" and (metrics["format_bytes"] != len(golden) or data):
                    raise RuntimeError(f"{variant} invalid format-only probe")
                if mode == "parse" and data:
                    raise RuntimeError(f"{variant} parse-only unexpectedly emitted stdout")
                if sink == "pipe" and mode not in ("parse", "format") and data != golden:
                    raise RuntimeError(f"{variant}/{mode} timed bytes changed")
                if pair:
                    raw.append({"case": mode, "sink": sink, "build": variant, "pair": pair, **metrics})
    keys = ("end_to_end_wall_ms", "parse_wall_ms", "parse_cpu_ms", "phase_wall_ms", "phase_cpu_ms")
    summary = {}
    for mode, sink in cases:
        fields = {}
        for variant in builds:
            rows = [r for r in raw if (r["case"], r["sink"], r["build"]) == (mode, sink, variant)]
            fields[variant] = stats(rows, keys)
        summary[f"{mode}/{sink}"] = fields
    return raw, summary


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--reference", required=True, type=Path)
    ap.add_argument("--candidate", required=True, type=Path)
    ap.add_argument("--output", required=True, type=Path)
    ap.add_argument("--repetitions", type=int, default=12)
    ap.add_argument("--smoke-only", action="store_true", help="Byte/exit contracts only; publish no timings")
    args = ap.parse_args()
    if not 6 <= args.repetitions <= 40:
        ap.error("choose 6–40 measured source pairs")
    if not args.smoke_only and not (
        os.name == "nt" and os.getenv("RUNNER_ENVIRONMENT") == "github-hosted"
        and os.getenv("GITHUB_REPOSITORY") == "native-rs/pack"
        and os.getenv("GITHUB_REF") == "refs/heads/qa/pack-list-phase-diagnostics"
    ):
        ap.error("benchmark only on the dedicated Windows QA branch; use --smoke-only elsewhere")
    builds = {}
    for name in ("reference", "candidate"):
        root = getattr(args, name)
        builds[name] = {"cli": exe(root, "native-pack"), "probe": exe(root, "list_phase_probe")}
    hashes = {name: {key: sha(Path(file).read_bytes()) for key, file in value.items()}
              for name, value in builds.items()}
    for key in ("cli", "probe"):
        if hashes["reference"][key] == hashes["candidate"][key]:
            raise RuntimeError(f"Reference and ZIP candidate share the same {key} SHA-256; invalid A/B")
    args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="pack-list-diagnostic-") as temp:
        work = Path(temp)
        archive = work / "pack-40000.zip"
        unicode_archive = work / "pack-mixed.zip"
        fixture(archive)
        fixture(unicode_archive, True)
        golden, parity = behavior(builds, archive, unicode_archive)
        meta = {"entries": ENTRIES, "archive_bytes": archive.stat().st_size, "archive_sha256": sha(archive.read_bytes()),
                "stdout_bytes": len(golden["many"]), "stdout_sha256": sha(golden["many"]),
                "mixed_stdout_sha256": sha(golden["mixed"]), "scenario": "matched warm separate-process A/B",
                "platform": platform.platform(), "python": platform.python_version(), "behavior": parity,
                "build_hashes": hashes}
        (args.output / "behavior.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")
        if not args.smoke_only:
            raw, summary = benchmark(builds, archive, golden["many"], args.repetitions)
            (args.output / "timings.json").write_text(json.dumps(raw, indent=2), encoding="utf-8")
            (args.output / "summary.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
            print(json.dumps(summary, indent=2))
    print("Byte-identical CLI/probe output and original nonzero reader-close verified on both binaries.")


if __name__ == "__main__":
    main()
