"""Read-only receipt generator for the isolated v0.3.5 Pack evaluation."""
import hashlib,io,json,subprocess,zipfile
from pathlib import Path
REPO='repos/native-rs/pack'
RUN=50634232988
QA='b162864136b4c315e53e32a188a4b1a0a072489b'
RC='e61f4d314d00a626b922babf0586efae473ed8d2'
TREE='247b3bf2d69378b0bdad8099627f1b3a2de44452'
SRCSDK='0ba94c5078e3131b650c033aa9d762d8e1e13471'
def api(s): return json.loads(subprocess.check_output(['gh','api',REPO+'/'+s]))
def sha(b): return hashlib.sha256(b).hexdigest()
arts=api(f'actions/runs/{RUN}/artifacts')['artifacts']
def art(k,n):
    l=[a for a in arts if a['name']==n and not a['expired']]
    assert len(l)==1
    a=l[0]
    b=subprocess.check_output(['gh','api',REPO+'/actions/artifacts/'+str(a['id'])+'/zip'])
    assert len(b)==a['size_in_bytes'] and sha(b)==a['digest'].removeprefix('sha256:')
    return {'id':a['id'],'size':len(b),'name':n,'sha256':sha(b)},zipfile.ZipFile(io.BytesIO(b))
a,p=art('package','Pack-0.3.5-verified-not-published')
b,z=art('proof','Pack-0.3.5-upgrade-and-ownership')
hb,hz=art('hub','Pack-0.3.5-hub-resolver')
hub=json.loads(hz.read('hub.json'))
assert hub['hub_commit']=='9ac4dbedaa47999aed4353c8c42ba763c0b096a1'
assert [(x['installed'],x['future_record'],x['future_offer']) for x in hub['checks']]==[('0.3.4','synthetic',True),('0.3.5','synthetic',False)]
records={'upgrade':'pack-035-upgrade/upgrade.json','menu':'pack-035-menu/pack-explorer.json','ui':'pack-035-upgrade/candidate/redesign-smoke.json','bridge':'pack-035-upgrade/bridge/sample.json'}
ui=json.loads(z.read(records['ui']))
assert len(ui['Runs'])==2 and all(r['CreatedThroughWindow'] for r in ui['Runs'])
name='Pack-Preview-Setup-0.3.5-x64.exe'
assert set(p.namelist())=={name,name+'.sha256'}
files={key:{'bytes':len(p.read(key)),'sha256':sha(p.read(key))} for key in sorted(p.namelist())}
assert hub['executable_sha256']==files[name]['sha256']
base=api('commits/v0.3.4')['sha']
assert base=='5fb2a0b391af439eee4f8070084f3c47b713beb4'
manifest={'schema':1,'tag':'v0.3.5','version':'0.3.5','release_commit':RC,'release_tree':TREE,
'expected_previous_latest':'v0.3.4','expected_previous_commit':base,'payload_sha256':ui['BinarySha256'].lower(),
'source':{'repository':'native-rs/pack','run':RUN,'workflow':'.github/workflows/pack-035-qa.yml','commit':QA,
'steps':['Build exact desktop and standard installer, without publishing','Upgrade exact public 0.3.4 including locked-uninstaller rollback and normal packaged UI','Recheck installed context-menu ownership on identical candidate bytes'],
'qa_only_paths':['.github/workflows/pack-035-qa.yml','scripts/test-035-upgrade.ps1','scripts/test-035-menu.ps1','scripts/test-035-hub.ps1'],
'records':records,'proof':b,'package':a},'runtime_sdk':SRCSDK,'installer_sdk':SRCSDK,'design':'2ad196d9a4d106831f4df29f02643071a7b9f803','assets':files}
out=Path('rc-receipt');out.mkdir()
(out/'v0.3.5.json').write_text(json.dumps(manifest,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
(out/'v0.3.5.notes.md').write_bytes(Path('release-notes/v0.3.5.md').read_bytes())
(out/'hub-035.json').write_bytes(hz.read('hub.json'))
print('RC_MANIFEST='+json.dumps(manifest,ensure_ascii=False,separators=(',',':')))
