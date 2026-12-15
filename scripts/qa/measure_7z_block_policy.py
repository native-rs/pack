#!/usr/bin/env python3
"""QA: use unchanged Pack, official 7-Zip, and a fixed-codec block policy probe."""
import argparse
import gzip
import hashlib
import importlib.util
import json
import math
import os
import platform
import random
import shutil
import statistics
import subprocess
import tempfile
import time
from pathlib import Path


MIB = 1024 * 1024
REVIEWED_BASE = '8c0bfa152080b281551ffb369e539078bc5d42b2'
WINDOWS_SEVEN = 'dd3757f31c97e33776f2590317d4fb12f2da075db3dbb1e3f94d0f2a01d84ffa'
WINDOWS_PROBE = 'e24fe593c350693f6054f915d4cd05170e7a5a5049f5091ce295e2cda6bb5562'
STOCK_FAST = ('-mx=1', '-mmt=4')
STOCK_NORMAL = ('-mx=5', '-mmt=4')
PARAMS = '-m0=LZMA2:d=256k:fb=128:mf=HC4:mc=4:lc=3:lp=0:pb=2:a=0'
POLICIES = [(4, w, 'stream') for w in (1, 2, 4)] + [(16, w, 'stream') for w in (1, 2, 4)] + [(4, 2, 'preload'), (16, 2, 'preload')]


def digest(file):
    with file.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def manifest(root):
    return {p.relative_to(root).as_posix(): (p.stat().st_size, digest(p))
            for p in sorted(root.rglob('*')) if p.is_file()}


def fixture(name, root, source, pe, smoke):
    rng = random.Random({'project': 20328, 'mixed': 4737, 'large-single': 27764}[name])
    root.mkdir()
    if name == 'large-single':
        # One ordinary large file: not allowed to become multiple archive entries.
        with (root / 'telemetry.csv').open('wb') as out:
            for j in range(64 if not smoke else 9):
                row = f'2026-12-15 18:20:00,{j},stock/depot,4621.9,false\n'.encode()
                out.write((row * (768*1024 // len(row)+1))[:768*1024]); out.write(rng.randbytes(256*1024))
        return
    # Real checked-in Pack source and media, and a real PE/entropy-distribution anchor.
    for sub in ('src', 'desktop/src', 'installer/art', 'media'):
        for p in (source/sub).rglob('*'):
            if p.is_file() and p.stat().st_size:
                to = root/'public'/p.relative_to(source)
                to.parent.mkdir(parents=True, exist_ok=True); shutil.copyfile(p, to)
    shutil.copyfile(pe, root / 'public' / 'portable-tool.exe')
    if name == 'project':
        for n in range(768 if not smoke else 24):
            d = root / 'reports' / f'day-{n%16:02d}'
            d.mkdir(parents=True, exist_ok=True)
            b = f'{{"store":{n%14},"id":{n},"events":["copy","sync","finish"],"source":"client"}}\n'.encode()
            (d / f'report-{n:04d} из архива.jsonl').write_bytes((b * 256)[:16*1024] + rng.randbytes(512))
    else:
        (root/'mixed').mkdir()
        for n in range(24 if not smoke else 4):
            line = f't=10:30:45 user={n} level=INFO flow=open success=true dir=Документы\n'.encode()
            (root/'mixed'/f'{n:02d}-log.txt').write_bytes((line * (MIB//len(line)+1))[:MIB])
            (root/'mixed'/f'{n:02d}-payload.bin').write_bytes(rng.randbytes(512*1024))
            # Bytes already behind a real compression/container boundary.
            (root/'mixed'/f'{n:02d}-export.gz').write_bytes(gzip.compress(rng.randbytes(384*1024), mtime=0))


def run(cmd, cwd):
    p = subprocess.run([str(x) for x in cmd], cwd=cwd, stdin=subprocess.DEVNULL, capture_output=True, timeout=240, check=False)
    if p.returncode:
        raise RuntimeError(f'{Path(cmd[0]).name} exit {p.returncode}: {p.stderr[-450:]!r} {p.stdout[-450:]!r}')
    return p.stdout


def received_archive(seven, archive, cwd, golden, technical=False):
    # Extract with the independent official reader on every verified sample, outside measurement.
    dest = cwd / 'output'; dest.mkdir()
    try:
        run([seven, 'x', '-y', '-bd', '-bso0', '-bsp0', f'-o{dest}', archive], cwd)
        if manifest(dest) != golden:
            raise RuntimeError('decoded paths/lengths/SHA-256 differ')
    finally:
        shutil.rmtree(dest)
    result = {'archive_bytes': archive.stat().st_size, 'archive_sha256': digest(archive)}
    if technical:
        lines = run([seven, 'l', '-slt', '-sccUTF-8', archive], cwd).decode('utf-8-sig').splitlines()
        result['reported_methods'] = sorted({s[9:] for s in lines if s.startswith('Method = ')})
        result['reported_block_count'] = next((int(s[9:]) for s in lines if s.startswith('Blocks = ')), None)
        if not result['reported_methods'] or result['reported_block_count'] is None:
            raise RuntimeError('7-Zip did not report format/codec/block evidence')
    return result


def setting_name(block, workers, feed):
    return f'pack-probe-{block}m-{workers}w-{feed}'


def measure_windows(path):
    if digest(path) != WINDOWS_PROBE:
        raise RuntimeError('wrong prior reviewed Windows Job timing helper')
    spec = importlib.util.spec_from_file_location('pack_owned_job', path)
    mod = importlib.util.module_from_spec(spec); spec.loader.exec_module(mod)
    return mod.measure


def valid_job_observation(raw, expected_processes):
    if type(raw['job_total_processes']) is not int or raw['job_total_processes'] not in (1, 2):
        return 'unexpected total processes in isolated Job'
    for key in ('wall_ms','cpu_ms','peak_ws_kib'):
        if type(raw[key]) not in (float, int) or not math.isfinite(raw[key]) or raw[key] <= 0:
            return f'invalid {key} in isolated Job'
    if expected_processes is not None and raw['job_total_processes'] != expected_processes:
        return 'Job process count differs across the paired arms'
    return None


def med(values):
    return statistics.median(values)


def summarize(rows, compare):
    out = {}
    for label in sorted({r['case'] for r in rows}):
        ours = [r for r in rows if r['case'] == label]
        ref = [r for r in rows if r['case'] == compare]
        selected = ('wall_ms','cpu_ms','peak_ws_kib','archive_bytes')
        out[label] = {m: med(r[m] for r in ours if r[m] is not None) for m in selected
                      if all(r[m] is not None for r in ours)}
        out[label]['p95_wall_ms'] = sorted(r['wall_ms'] for r in ours)[math.ceil(.95 * len(ours)) - 1]
        if not ref or label == compare:
            continue
        limits = {'wall_ms': .90, 'cpu_ms': .95, 'peak_ws_kib': .95, 'archive_bytes': 1.01}
        verdict = {}
        for metric, threshold in limits.items():
            ratios = [r[metric] / t[metric] for r,t in zip(ours,ref,strict=True) if r[metric] is not None and t[metric]]
            if len(ratios) == len(ours):
                verdict[metric] = {'paired_median_ratio': med(ratios), 'pairs_within_limit': sum(v<=threshold for v in ratios), 'threshold': threshold}
        ref_p95 = sorted(r['wall_ms'] for r in ref)[math.ceil(.95 * len(ref)) - 1]
        enough = len(ours) >= 12 and len(ref) >= 12
        out[label]['against_'+compare] = {
            'metrics': verdict, 'p95_wall_not_regressed': out[label]['p95_wall_ms'] <= ref_p95,
            'discovery_only': not enough or label.startswith('pack-probe'),
            'meets_numeric_targets': enough and len(verdict) == len(limits) and
                out[label]['p95_wall_ms'] <= ref_p95 and all(
                    d['paired_median_ratio'] <= d['threshold'] and
                    d['pairs_within_limit'] >= math.ceil(.75 * len(ours)) for d in verdict.values()
                ),
        }
        # No discovery-screen winner is labelled production superiority.
        out[label]['status'] = 'diagnostic_only' if len(ours) < 12 or label.startswith('pack-probe') else 'confirm_with_windows11_and_installed_app'
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    for param in ('source','pack','probe','seven','output'):
        ap.add_argument('--'+param, type=Path, required=True)
    ap.add_argument('--pe-fixture', type=Path)
    ap.add_argument('--windows-job', type=Path)
    ap.add_argument('--pairs', type=int, default=3)
    ap.add_argument('--smoke', action='store_true')
    a = ap.parse_args()
    if not a.smoke and (os.name != 'nt' or os.environ.get('RUNNER_ENVIRONMENT') != 'github-hosted'
                        or os.environ.get('GITHUB_REPOSITORY') != 'native-rs/pack'
                        or os.environ.get('GITHUB_REF') != 'refs/heads/bench/pack-7z-block-policy'):
        ap.error('timing only on the owned Windows bench branch; use --smoke elsewhere')
    if not 1 <= a.pairs <= 16:
        ap.error('1-16 paired repetitions')
    for param in ('source','pack','probe','seven','output'):
        setattr(a,param,getattr(a,param).resolve())
    if run(['git','rev-parse','HEAD'],a.source).decode().strip() != REVIEWED_BASE:
        # Workflow passes its verified exact reference checkout here, not the QA commit.
        raise RuntimeError('public source fixture must come from the exact Windows-tested .32 commit')
    if digest(a.pack) == digest(a.probe):
        raise RuntimeError('reused CLI and phase build')
    if not a.smoke and digest(a.seven) != WINDOWS_SEVEN:
        raise RuntimeError('wrong official x64 7za 26.06')
    job = None if a.smoke else measure_windows(a.windows_job.resolve())
    pe = (a.pe_fixture or a.seven).resolve()
    if not a.smoke and digest(pe) != WINDOWS_SEVEN:
        raise RuntimeError('unexpected public PE fixture')
    report = {'environment': {'os':platform.platform(),'cpu':platform.processor(),'logical_cpus':os.cpu_count(),
                'python':platform.python_version()}, 'smoke':a.smoke,'source':REVIEWED_BASE,
              'binaries':{k:digest(getattr(a,k)) for k in ('pack','probe','seven')}, 'datasets':{},
              'stock_fast_options':STOCK_FAST, 'stock_normal_options':STOCK_NORMAL,
              'matched_1t_options':(PARAMS,'-mmt=1','-mf=off','-mqs=off','-ms=128f4m'),
              'auto_filter_control': 'identical to matched 4m/1t except -mf=on; changes filter eligibility and may alter grouping',
              'memory_scope':'peak sampled sum of live working sets in the owned Job, not root-only or peak private; short-lived processes can be missed and shared pages double-counted',
              'timing_scope':'warm NTFS CLI create, whole owned Job lifetime user+kernel CPU including exited processes; match Job process count across all arms of each corpus; no installed-app claim'}
    a.output.parent.mkdir(parents=True,exist_ok=True)
    save = lambda: a.output.write_text(json.dumps(report,indent=2,ensure_ascii=True)+'\n',encoding='utf-8')
    try:
        with tempfile.TemporaryDirectory(prefix='pack-7z-policy-') as name:
            cwd=Path(name)
            for scenario in ('project','mixed','large-single'):
                fixture_root=cwd/scenario/'dataset'; fixture_root.parent.mkdir()
                fixture(scenario,fixture_root,a.source,pe,a.smoke)
                golden={f'dataset/{k}':v for k,v in manifest(fixture_root).items()}
                rec={'entries':len(golden),'input_bytes':sum(v[0] for v in golden.values()),'fixture_manifest_sha256':hashlib.sha256(json.dumps(golden,sort_keys=True).encode()).hexdigest(),
                     'rows':[],'job_observations':[],'job_total_processes':None,'status':'running','phase_runs':{},'layout':{}}
                report['datasets'][scenario]=rec; save()
                base=['a','-t7z','-y','-bd','-bso0','-bsp0']
                archive=cwd/'pack-policy.7z'
                commands={'pack-0.3.2-reviewed':[a.pack,'create',archive,fixture_root],
                          '7zip-26.06-fast-4t':[a.seven,*base,*STOCK_FAST,archive,'dataset'],
                          '7zip-26.06-normal-4t':[a.seven,*base,*STOCK_NORMAL,archive,'dataset']}
                if scenario != 'large-single':
                    for block in (4,16):
                        commands[f'7zip-26.06-matched-{block}m-1t']=[a.seven,*base,PARAMS,'-mmt=1','-mf=off','-mqs=off',f'-ms=128f{block}m',archive,'dataset']
                    # Exact toggle against matched-4m; automatic filters can also change grouping.
                    commands['7zip-26.06-matched-4m-1t-auto-filter']=[a.seven,*base,PARAMS,'-mmt=1','-mf=on','-mqs=off','-ms=128f4m',archive,'dataset']
                    for block,workers,feed in POLICIES:
                        key=setting_name(block,workers,feed)
                        commands[key]=[a.probe,fixture_root,archive,block,workers,feed]
                measure_cwd=fixture_root.parent
                keys=list(commands)
                for pair in range(1 if a.smoke else a.pairs+1):
                    start=pair % len(keys)
                    order=keys[start:]+keys[:start]
                    if pair%2: order.reverse()
                    pending=[]
                    for key in order:
                        archive.unlink(missing_ok=True)
                        cmd=[str(x) for x in commands[key]]
                        if pair and job:
                            wall, rss, cpu, processes=job(cmd,measure_cwd)
                            raw={'pair':pair,'case':key,'wall_ms':wall,'cpu_ms':cpu,
                                 'peak_ws_kib':rss,'job_total_processes':processes,'status':'unverified'}
                            rec['job_observations'].append(raw)
                            problem=valid_job_observation(raw,rec['job_total_processes'])
                            if problem:
                                for metric in ('wall_ms','cpu_ms','peak_ws_kib'):
                                    if isinstance(raw[metric],float) and not math.isfinite(raw[metric]):
                                        raw[metric]=repr(raw[metric]) # diagnostic remains strict JSON
                                raw.update(status='rejected',reason=problem)
                                rec['status']='invalid'
                                save()
                                raise RuntimeError(f'{scenario}/{key}/pair {pair}: {problem}: {raw}')
                            rec['job_total_processes']=processes
                        else:
                            details=run(cmd,measure_cwd)
                            if key.startswith('pack-probe'):
                                phase=json.loads(details)
                                if phase['entries'] != rec['entries'] or phase['input_bytes'] != rec['input_bytes']:
                                    raise RuntimeError('phase driver changed the fixture')
                                rec['phase_runs'][key]=phase
                            wall=rss=cpu=None
                        row=received_archive(a.seven,archive,cwd,golden,technical=not pair)
                        if not pair:
                            rec['layout'][key]=row
                            if key.startswith('pack-probe') and rec['phase_runs'][key]['blocks'] != row['reported_block_count']:
                                raise RuntimeError('phase did not create its claimed block count')
                        else:
                            raw['status']='decoded'
                            pending.append((raw,row))
                    for block in (4,16) if scenario != 'large-single' else ():
                        profiles=[v for k,v in rec['layout'].items() if k.startswith(f'pack-probe-{block}m-')]
                        if len({v['archive_sha256'] for v in profiles}) != 1:
                            raise RuntimeError('the fixed-block probe changed bytes by feed or worker count')
                    # No partial or unverified paired rows enter a summary. Full Job observations
                    # remain visible separately, including rejected or incomplete rounds.
                    for sample,result in pending:
                        sample['status']='accepted'
                        rec['rows'].append({**sample,**result})
                    save()
                if rec['rows']:
                    rec['summary']=summarize(rec['rows'],'7zip-26.06-fast-4t')
                    rec['against_normal']=summarize(rec['rows'],'7zip-26.06-normal-4t')
                archive.unlink(missing_ok=True)
                rec['status']='smoke_verified' if a.smoke else 'discovery_verified'
                save()
    except Exception as error:
        report['failure']=str(error)
        for record in report['datasets'].values():
            if record['status']=='running': record['status']='invalid'
        save(); raise
    print('Official 7-Zip decoded all requested fixtures byte-for-byte; see the result for phases and measurement scope.')


if __name__ == '__main__':
    main()
