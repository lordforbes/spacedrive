#!/usr/bin/env python3
"""Collect license files from the installed web dependency tree, without local paths."""
import hashlib,json,re,shutil
from pathlib import Path
root=Path(__file__).resolve().parents[2]
out=root/'web-dependency-notices';out.mkdir(exist_ok=True)
records=[];seen=set()
manifests=list((root/'node_modules/.bun').glob('*/node_modules/*/package.json'))+list((root/'node_modules/.bun').glob('*/node_modules/@*/*/package.json'))
for manifest in manifests:
 try:
  info=json.loads(manifest.read_text());name=info['name'];version=info['version']
 except (OSError,ValueError,KeyError):continue
 key=(name,version)
 if key in seen:continue
 seen.add(key);files=[]
 prefix=re.sub(r'[^a-zA-Z0-9_.-]','_',name+'-'+version)+'-'+hashlib.sha256((name+'@'+version).encode()).hexdigest()[:8]
 for pattern in ('LICENSE*','LICENCE*','COPYING*','NOTICE*','license*'):
  for source in manifest.parent.glob(pattern):
   if source.is_file():
    filename=prefix+'-'+source.name
    if filename not in files:shutil.copyfile(source,out/filename);files.append(filename)
 records.append({'name':name,'version':version,'license':info.get('license'),'repository':info.get('repository'),'files':files})
(out/'inventory.json').write_text(json.dumps(sorted(records,key=lambda p:(p['name'],p['version'])),indent=2)+'\n')
print('Web dependency license records:',len(records))
