#!/usr/bin/env python3
"""THROWAWAY: run in the pinned direnv shell; no production crate changes."""
from pathlib import Path
import hashlib
import json
import os
import shlex
import subprocess

here=Path(__file__).resolve().parent
generated=here/'generated'
generated.mkdir(exist_ok=True)
log=[]
def run(args,quiet=False):
    result=subprocess.run(['rtk','proxy',*map(str,args)],cwd=here,text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
    if not quiet: print(result.stdout,end='')
    log.append('$ '+shlex.join(map(str,args))+'\n'+('Structured output saved to dependency-provenance.json\n' if quiet else result.stdout))
    if result.returncode: raise SystemExit(result.returncode)
    return result.stdout

# Make the bundled backend choice explicit even if a user's environment requests
# pkg-config discovery. No arbitrary environment dump or global changes.
os.environ.pop('ZSTD_SYS_USE_PKG_CONFIG',None)
cflags=shlex.split(run(['root-config','--cflags']))
libs=shlex.split(run(['root-config','--libs']))
oracle=generated/'root-codec-oracle'
run(['c++',*cflags,here/'root_codec_oracle.cxx','-o',oracle,*libs])
run([oracle,'produce',here/'fixtures'])
run(['rustc','-Vv'])
run(['cargo','-V'])
run(['cargo','run','--locked','--manifest-path',here/'Cargo.toml','--',here/'fixtures'])
for name in ['rust.zlib','checksummed.zstd','large-window.zstd','large-dictionary.xz']:
    run([oracle,'verify',here/'fixtures',name])
feature_graph=run(['cargo','tree','--locked','-e','features','--manifest-path',here/'Cargo.toml'])
metadata=json.loads(run(['cargo','metadata','--locked','--format-version','1','--manifest-path',here/'Cargo.toml'],quiet=True))
packages=[{k:p.get(k) for k in ['name','version','license','rust_version','source']} for p in metadata['packages']]
(here/'dependency-provenance.json').write_text(json.dumps(packages,indent=2)+'\n')
manifest=[{'file':p.name,'bytes':p.stat().st_size,'sha256':hashlib.sha256(p.read_bytes()).hexdigest()} for p in sorted((here/'fixtures').iterdir()) if p.is_file()]
(here/'fixture-manifest.json').write_text(json.dumps(manifest,indent=2)+'\n')
(here/'dependency-features.txt').write_text(feature_graph)
(here/'observed-run.txt').write_text(''.join(log))
print('PROBE COMPLETE: observed-run.txt, locked dependency provenance, and fixture hashes recorded.')
