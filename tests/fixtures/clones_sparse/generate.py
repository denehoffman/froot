#!/usr/bin/env python3
"""Pinned sparse producer/readback with ROOT-free fixture hash checks."""
from pathlib import Path
import hashlib, json, shlex, subprocess, sys, tempfile
directory=Path(__file__).resolve().parent
mode=sys.argv[1:]
manifest_path=directory/"manifest.json"
def digest():
    data=(directory/"sparse.root").read_bytes()
    return {"path":"sparse.root","size_bytes":len(data),"sha256":hashlib.sha256(data).hexdigest()}
if mode==["--check"]:
    assert json.loads(manifest_path.read_text())["fixture"]==digest()
    print("Sparse clones fixture hashes verified without ROOT");raise SystemExit(0)
if mode not in ([],["--verify"]):raise SystemExit("usage: generate.py [--check|--verify]")
def config(flag):return subprocess.check_output(["root-config",flag],text=True).strip()
assert config("--version")=="6.40.04"
with tempfile.TemporaryDirectory(prefix="froot-sparse-clones-") as temporary:
    executable=Path(temporary)/"producer"
    subprocess.run(["c++",*shlex.split(config("--cflags")),str(directory/"producer.cxx"),"-o",str(executable),*shlex.split(config("--libs"))],check=True)
    subprocess.run([str(executable),"verify" if mode else "generate"],cwd=directory,check=True)
inventory=json.loads((directory/"inventory.json").read_text());(directory/"inventory.json").unlink()
data=(directory/"sparse.root").read_bytes()
def integer(at,width):return int.from_bytes(data[at:at+width],"big")
def after_string(at):
    length=data[at];at+=1
    if length==255:length=integer(at,4);at+=4
    return at+length
def presence(at):return after_string(after_string(at+16))+8
def event_body(event):
    basket=next(b for b in inventory["branches"][0]["baskets"] if b["start"]<=event<b["end"])
    at=basket["offset"];key_bytes=integer(at+14,2);last=integer(at+key_bytes-5,4)
    entry=at+integer(at+last+4+4*(event-basket["start"]),4)
    return entry+data[entry]+2
key=inventory["standalone"][0];body=key["offset"]+key["key_bytes"];first=presence(body)
hole=first+1+(integer(first+1,4)&0x3fffffff)+4
assert data[hole]==0 and data[hole+1]==1
mutations=[{"name":"invalid_slot","offset":hole,"replacement_hex":"02","expected":"Malformed"},
           {"name":"hole_claims_payload","offset":hole,"replacement_hex":"01","expected":"Unsupported"},
           {"name":"persistent_reference","offset":first+13,"replacement_hex":"00000010","expected":"Unsupported"},
           {"name":"event7_invalid_slot","offset":presence(event_body(7)),"replacement_hex":"02","expected":"Malformed"}]
manifest={"producer":{"root_version":config("--version"),"prefix":config("--prefix"),"environment":"repository flake.lock","platform":"x86_64-unknown-linux-gnu","features":config("--features"),"cflags":config("--cflags"),"compiler":subprocess.check_output(["c++","--version"],text=True).splitlines()[0]},"source_revision":"ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)","fixture":digest(),"inventory":inventory,"format":{"array":4,"TLorentzVector":4,"TVector3":3,"TObject":1,"compression":0,"bypass":False,"lower_bound":-3,"status_bits":512,"original_capacity":100},"extents":[0,3,4,8,4,5,2,6,0],"occupied_slots":[[],[0,1,2],[0,2],[0,2],[1,3],[],[0,1],[0],[]],"expected":"slot j of event i has x=i*100+j+.25, y=-x,z=x+.5,E=x+10; element ID=i*1000+j; array ID=70+i; name sparse-even at even i, hex 7370617273652dff2d6e616d65 otherwise","oracle":"ROOT fresh/autodelete arrays verify every slot, complete declared extent, coordinates, IDs, names, bounds, status bits and versions","mutations":mutations}
if mode:
    saved=json.loads(manifest_path.read_text());assert saved["fixture"]==manifest["fixture"] and saved["inventory"]==inventory and saved["mutations"]==mutations
else:manifest_path.write_text(json.dumps(manifest,indent=2)+"\n")
print("Pinned ROOT sparse objectwise clones verified")
