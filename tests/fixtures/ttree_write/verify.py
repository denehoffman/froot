#!/usr/bin/env python3
"""Fresh Rust outputs plus pinned independent ROOT; --verify checks recorded hashes."""
from pathlib import Path
import hashlib
import json
import os
import shlex
import subprocess
import sys
import tempfile
directory = Path(__file__).resolve().parent
root = directory.parents[2]
mode = sys.argv[1:]
if mode not in ([], ["--verify"]):
    raise SystemExit("usage: verify.py [--verify]")
def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()
if config("--version") != "6.40.04":
    raise SystemExit("Pinned ROOT 6.40.04 required")
cases = [(0,b"events",b"value.I",False), (19,b"events",b"value.I",False),
         (250,b"events",b"value.I",False), (19,b"events",b"value.I",True),
         (19,b"t\xff"+b"t"*298,b"x."+b"x"*258,False)]
outputs = []
with tempfile.TemporaryDirectory(prefix="froot-write-readback-") as temporary:
    temporary = Path(temporary)
    executable = temporary / "verify"
    subprocess.run(["c++", *shlex.split(config("--cflags")), str(directory / "verify.cxx"),
                    "-o", str(executable), *shlex.split(config("--libs"))], check=True)
    for number,(count,tree,field,flush) in enumerate(cases):
        output = temporary / f"output-{number}.root"
        subprocess.run(["cargo", "run", "--locked", "--quiet", "--example", "write_i32", "--",
                        os.fsencode(output), str(count), tree, field, "flush" if flush else "buffer"], cwd=root, check=True)
        subprocess.run([str(executable), os.fsencode(output), str(count), tree, field], check=True)
        data = output.read_bytes()
        outputs.append({"entries":count, "tree_name_hex":tree.hex(), "field_name_hex":field.hex(),
                        "basket_target_entries":7, "append_chunk_entries":5, "flush_each_chunk":flush,
                        "size_bytes":len(data), "sha256":hashlib.sha256(data).hexdigest()})
manifest_path = directory / "output-manifest.json"
manifest = {"oracle_root_version":config("--version"), "oracle_prefix":config("--prefix"),
            "rustc":subprocess.check_output(["rustc", "--version"],text=True).strip(),
            "environment":"repository flake.lock", "platform":"x86_64-unknown-linux-gnu",
            "format":{"file_version":64004,"file_positions":32,"tree":20,"branch":13,"leaf":2,"leaf_i32":1,
                      "basket":3,"basket_key":1004,"compression":0,"timestamp":"2026-01-01 00:00:00","uuid":"nil"},
            "oracle":"ROOT verifies finalized EOF/free tail, class declarations, key lists, branch/leaf metadata, basket indexes/counters and every value",
            "outputs":outputs}
if mode:
    if json.loads(manifest_path.read_text())["outputs"] != outputs:
        raise SystemExit("Qualified Rust output hashes differ")
else:
    manifest_path.write_text(json.dumps(manifest,indent=2)+"\n")
print("Pinned ROOT verified five fresh Rust output profiles and complete file/class bookkeeping")
