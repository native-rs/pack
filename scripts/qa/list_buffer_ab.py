#!/usr/bin/env python3
"""Compare only two independently compiled Pack CLI binaries. No installer or shell changes."""
import argparse
import hashlib
import json
import os
import platform
import statistics
import subprocess
import tempfile
import time
import zipfile
from pathlib import Path


ENTRIES = 40_000


def digest(data):
    return hashlib.sha256(data).hexdigest()


def create_zip(path, entries):
    # The 40k generator and DOS timestamp match the Windows phase diagnostic.
    with zipfile.ZipFile(path, 'w', compression=zipfile.ZIP_STORED) as out:
        for name, data in entries:
            out.writestr(zipfile.ZipInfo(name, (2026, 12, 15, 12, 0, 0)), data)


def collect(exe, archive, sink):
    start = time.perf_counter_ns()
    run = subprocess.run([exe, 'list', archive], stdout=sink, stderr=subprocess.PIPE,
                         timeout=30, check=False)
    elapsed = (time.perf_counter_ns() - start) / 1_000_000
    if run.returncode != 0 or run.stderr:
        raise RuntimeError(f'unexpected status {run.returncode}, stderr {run.stderr[-350:]!r}')
    return run.stdout, elapsed


def close_reader(exe, archive):
    with subprocess.Popen([exe, 'list', archive], stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE) as child:
        try:
            first = child.stdout.readline(1024)
            child.stdout.close()
            code = child.wait(timeout=30)
            stderr = child.stderr.read()
        finally:
            if child.poll() is None:
                child.kill()
        if not first or code == 0 or b'failed printing to stdout:' not in stderr:
            raise RuntimeError(f'closing the stdout reader did not fail as before: {code} {stderr[-350:]!r}')
        return {'exit_code': code, 'first_line_sha256': digest(first), 'stdout_failure_diagnostic': True}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--baseline', type=Path, required=True)
    parser.add_argument('--buffered', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--smoke-only', action='store_true')
    args = parser.parse_args()
    if not args.smoke_only and not (
        os.name == 'nt' and os.environ.get('RUNNER_ENVIRONMENT') == 'github-hosted'
        and os.environ.get('GITHUB_REPOSITORY') == 'native-rs/pack'
        and os.environ.get('GITHUB_REF') == 'refs/heads/qa/pack-list-buffer'
    ):
        parser.error('timing is for the isolated Windows QA branch only; use --smoke-only elsewhere')
    builds = {name: getattr(args, name).resolve(strict=True) for name in ('baseline', 'buffered')}
    hashes = {name: digest(file.read_bytes()) for name, file in builds.items()}
    if hashes['baseline'] == hashes['buffered']:
        raise RuntimeError('identical executables invalidate this A/B')
    report = {'platform': platform.platform(), 'python': platform.python_version(),
              'sha256': hashes, 'entries': ENTRIES, 'terminal': 'not exercised by this pipe/file pilot',
              'fixtures': {}, 'rows': []}
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='pack-redirected-list-') as td:
        folder = Path(td)
        many, mixed, empty = (folder / f'{label}.zip' for label in ('many', 'mixed', 'empty'))
        create_zip(many, ((label, (label+'\n').encode() * (1 + n % 8)) for n in range(ENTRIES)
                           for label in [f'{n:05d}-archive-report.txt']))
        create_zip(mixed, [('reports/', b''), ('reports/Копия résumé.txt', b'\x00\xff\n'),
                           ('empty.zero', b''), ('данные-漢字.bin', b'x' * 10_000)])
        create_zip(empty, [])
        stdout = {}
        for archive, line_count in ((many, ENTRIES), (mixed, 4), (empty, 0)):
            expected, _ = collect(builds['baseline'], archive, subprocess.PIPE)
            stdout[archive] = expected
            if expected.count(b'\n') != line_count:
                raise RuntimeError(f'golden output incomplete: {archive.name}')
            if archive == mixed and (not expected.startswith('       —  reports/\n'.encode()) or '漢字'.encode() not in expected):
                raise RuntimeError('golden output did not exercise directories/Unicode')
            for name, exe in builds.items():
                pipe, _ = collect(exe, archive, subprocess.PIPE)
                file = folder / 'output.txt'
                with file.open('wb') as sink:
                    collect(exe, archive, sink)
                if pipe != expected or file.read_bytes() != expected:
                    raise RuntimeError(f'byte mismatch: {name}/{archive.name}')
            report['fixtures'][archive.name] = {'zip_sha256': digest(archive.read_bytes()),
                'lines': line_count, 'stdout_sha256': digest(expected), 'stdout_bytes': len(expected)}
        closes = {label: close_reader(exe, many) for label, exe in builds.items()}
        if closes['baseline'] != closes['buffered']:
            raise RuntimeError(f'early reader close changed: {closes}')
        report['early_reader_close'] = closes
        if not args.smoke_only:
            for pair in range(13):  # warm pass is excluded, alternate run order
                order = ('baseline', 'buffered') if pair % 2 == 0 else ('buffered', 'baseline')
                for name in order:
                    out, elapsed = collect(builds[name], many, subprocess.PIPE)
                    if out != stdout[many]:
                        raise RuntimeError(f'timed stdout changed: {name}')
                    if pair:
                        report['rows'].append({'pair': pair, 'build': name, 'wall_ms': elapsed})
            report['median_wall_ms'] = {name: statistics.median(row['wall_ms'] for row in report['rows'] if row['build'] == name)
                                        for name in builds}
    args.output.write_text(json.dumps(report, indent=2)+'\n', encoding='utf-8')
    print('Distinct CLI images; exact stdout bytes in pipe/file, UTF-8 order, and nonzero reader-close verified.')


if __name__ == '__main__':
    main()
