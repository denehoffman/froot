#!/usr/bin/env python3
"""Pinned producer/readback and ROOT-free hash checks."""
from pathlib import Path
import hashlib, json, shlex, subprocess, sys, tempfile
directory=Path(__file__).resolve().parent
mode=sys.argv[1:]
manifest_path=directory/"manifest.json"
def digest():
    data=(directory/"dense.root").read_bytes()
    return {"path":"dense.root","size_bytes":len(data),"sha256":hashlib.sha256(data).hexdigest()}
if mode==["--check"]:
    assert json.loads(manifest_path.read_text())["fixture"]==digest()
    print("Dense clones fixture hashes verified without ROOT");raise SystemExit(0)
if mode not in ([],["--verify"]):raise SystemExit("usage: generate.py [--check|--verify]")
def config(flag):return subprocess.check_output(["root-config",flag],text=True).strip()
assert config("--version")=="6.40.04"
with tempfile.TemporaryDirectory(prefix="froot-dense-clones-") as temporary:
    executable=Path(temporary)/"producer"
    subprocess.run(["c++",*shlex.split(config("--cflags")),str(directory/"producer.cxx"),"-o",str(executable),*shlex.split(config("--libs"))],check=True)
    subprocess.run([str(executable),"verify" if mode else "generate"],cwd=directory,check=True)
inventory=json.loads((directory/"inventory.json").read_text());(directory/"inventory.json").unlink()
data=(directory/"dense.root").read_bytes()
def integer(at,width):return int.from_bytes(data[at:at+width],"big")
def after_string(at):
    length=data[at];at+=1
    if length==255:length=integer(at,4);at+=4
    return at+length
def header(at):
    selector=after_string(at+16)
    count=after_string(selector)
    return {"bits":at+12,"selector_version":count-1,"count":count,"presence":count+8}
key=inventory["standalone"][0];body=key["offset"]+key["key_bytes"]
locations=header(body)
def event_header(basket):
    key_bytes=integer(basket["offset"]+14,2)
    last=integer(basket["offset"]+key_bytes-5,4)
    entry=basket["offset"]+integer(basket["offset"]+last+4,4)
    return header(entry+data[entry]+2)
mutations=[{"name":"memberwise","offset":locations["bits"],"replacement_hex":"00001100","expected":"Unsupported"},
           {"name":"sparse","offset":locations["presence"],"replacement_hex":"00","expected":"Unsupported"},
           {"name":"bad_presence","offset":locations["presence"],"replacement_hex":"02","expected":"Malformed"},
           {"name":"bad_count","offset":locations["count"],"replacement_hex":"7fffffff","expected":"Malformed"},
           {"name":"element_version","offset":locations["selector_version"],"replacement_hex":"35","expected":"Unsupported"},
           {"name":"nested_version","offset":locations["presence"]+1+20,"replacement_hex":"0002","expected":"Unsupported"},
           {"name":"event6_sparse","offset":event_header(inventory["branches"][0]["baskets"][2])["presence"],"replacement_hex":"00","expected":"Unsupported"},
           {"name":"event0_memberwise","offset":event_header(inventory["branches"][0]["baskets"][0])["bits"],"replacement_hex":"00001100","expected":"Unsupported"}]
manifest={"producer":{"root_version":config("--version"),"prefix":config("--prefix"),"environment":"repository flake.lock","platform":"x86_64-unknown-linux-gnu","features":config("--features"),"cflags":config("--cflags"),"compiler":subprocess.check_output(["c++","--version"],text=True).splitlines()[0]},"source_revision":"ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)","fixture":digest(),"inventory":inventory,"format":{"array":4,"TLorentzVector":4,"TVector3":3,"TObject":1,"compression":0,"bypass":False,"lower_bound":-3,"status_bits":256,"original_capacity":100},"lengths":[0,3,1,5,0,2,4,1,0],"expected":"element j of event i has coordinates x=i*100+j+.25, y=-x,z=x+.5,E=x+10; uniqueID=i*1000+j; array ID=50+i; name empty-dense at even i, hex 64656e73652dff2d6e616d65 otherwise","oracle":"ROOT fresh/autodelete readback verifies all dense slots, coordinates, IDs, names, lower bounds, status bits, versions and order"}
manifest["mutations"]=mutations
if mode:
    saved=json.loads(manifest_path.read_text());assert saved["fixture"]==manifest["fixture"] and saved["inventory"]==inventory and saved["mutations"]==mutations
else:manifest_path.write_text(json.dumps(manifest,indent=2)+"\n")
print("Pinned ROOT dense objectwise clones verified")
