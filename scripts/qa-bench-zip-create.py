from pathlib import Path
import tempfile,os,random,subprocess,hashlib,time,statistics as st,zipfile,sys,json
base,cand,seven,root=sys.argv[1:5]
pairs=int(sys.argv[5]) if len(sys.argv)>5 else 8
def metrics(cmd):
    import ctypes as ct
    from ctypes import wintypes as wt
    t0=time.perf_counter_ns()
    p=subprocess.Popen(cmd,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
    _,err=p.communicate()
    wall=(time.perf_counter_ns()-t0)/1e6
    if p.returncode:raise RuntimeError((cmd,p.returncode,err))
    t=[wt.FILETIME() for _ in range(4)]
    h=wt.HANDLE(int(p._handle))
    if not ct.windll.kernel32.GetProcessTimes(h,*(ct.byref(x) for x in t)):raise ct.WinError()
    cpu=sum((x.dwHighDateTime<<32)+x.dwLowDateTime for x in t[2:])/10000
    return dict(ms=round(wall,3),cpu=round(cpu,3))
def dig(x):return hashlib.sha256(x.read_bytes()).hexdigest()
rg=random.Random(310303)
data={}
with tempfile.TemporaryDirectory(prefix="pack-ab-",dir=root) as tmp:
    home=Path(tmp);out=home/'out.zip'
    for fixture,n,kind in [('stored-tiny',2500,'jpg'),('mixed-tiny',2500,'mixed'),('nested-dirs',1000,'folders'),('large-stored',1,'big'),('large-text',1,'text')]:
        src=home/fixture;src.mkdir()
        for i in range(n):
            suffix=(['xml','jpg','xml','jpg','xml'][i%5] if kind=='mixed' else kind)
            if suffix=='folders':(src/f'{i:05}').mkdir();continue
            if suffix=='big':(src/'large.png').write_bytes(rg.randbytes(16*1024*1024));continue
            if suffix=='text':(src/'large.txt').write_bytes((b'fixture archive testing / abcdefghijklmnopqrstuvwxyz\n'*400000));continue
            (src/f'{i:05}.{suffix}').write_bytes((f'<record n="{i}">abcabcabc</record>\n'.encode()*(1+i%18)) if suffix=='xml' else rg.randbytes(91+(i%611)))
        # warm file caches explicitly; no claim about cold or untested machines
        for path in src.iterdir():
            if path.is_file():path.read_bytes()
        runs={x:[] for x in ('base','candidate','7zip')};expected=None
        def rep(k):
            nonlocal_dummy=None
            cmd=([seven,'a','-tzip','-mx=0' if kind in ('jpg','big','folders') else '-mx=6',str(out),str(src)] if k=='7zip' else [base if k=='base' else cand,'create',str(out),str(src)])
            perf=metrics(cmd);perf['bytes']=out.stat().st_size
            sha=dig(out) if k!='7zip' else None
            if k!='7zip' and expected is not None and sha!=expected:raise AssertionError((k,fixture,sha,expected))
            perf['sha']=sha
            if k in ('candidate','7zip') and not runs[k]:
                with zipfile.ZipFile(out) as z:
                    assert z.testzip() is None
                    for p in src.iterdir():
                        name=src.name+'/'+p.name
                        if p.is_file():assert z.read(name)==p.read_bytes(),name
                        else:assert name+'/' in z.namelist()
                subprocess.run([seven,'t',str(out)],check=True,stdout=subprocess.DEVNULL)
            out.unlink()
            return perf
        expected=rep('base')['sha'];rep('candidate')
        for pair in range(pairs):
            order=('base','candidate') if pair%2==0 else ('candidate','base')
            for k in order:runs[k].append(rep(k))
        for jj in range(3): runs['7zip'].append(rep('7zip'))
        data[fixture]=runs
        print(fixture,{k:{h:st.median(r[h] for r in v) for h in ('ms','cpu','bytes')} for k,v in runs.items()},'wins',sum(c['ms']<b['ms'] for c,b in zip(runs['candidate'],runs['base'])),flush=True)
        Path(sys.argv[6] if len(sys.argv)>6 else '/tmp/pack-buf-results.json').write_text(json.dumps(data,indent=2))