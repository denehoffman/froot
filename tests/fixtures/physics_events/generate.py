#!/usr/bin/env python3
"""Pinned ROOT producer/readback; --check is ROOT-free."""
import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

directory = Path(__file__).resolve().parent
manifest_path = directory / "manifest.json"
mode = sys.argv[1:]
if mode == ["--check"]:
    for item in json.loads(manifest_path.read_text())["fixtures"]:
        data = (directory / item["path"]).read_bytes()
        assert len(data) == item["size_bytes"] and hashlib.sha256(data).hexdigest() == item["sha256"]
    print("Physics event fixture hashes verified without ROOT")
    raise SystemExit(0)
if mode not in ([], ["--verify"]):
    raise SystemExit("usage: generate.py [--check|--verify]")

def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()

assert config("--version") == "6.40.04"
with tempfile.TemporaryDirectory(prefix="froot-physics-events-") as temporary:
    executable = Path(temporary) / "producer"
    subprocess.run(["c++", *shlex.split(config("--cflags")), str(directory / "producer.cxx"),
                    "-o", str(executable), *shlex.split(config("--libs"))], check=True)
    subprocess.run([str(executable), "verify" if mode else "generate"], cwd=directory, check=True)
inventory = directory / "inventory.json"
fixtures = json.loads(inventory.read_text())
inventory.unlink()
for item in fixtures:
    data = (directory / item["path"]).read_bytes()
    item.update(size_bytes=len(data), sha256=hashlib.sha256(data).hexdigest())
manifest = {
    "producer": {"root_version": config("--version"), "prefix": config("--prefix"),
                 "features": config("--features"), "cflags": config("--cflags"),
                 "compiler": subprocess.check_output(["c++", "--version"], text=True).splitlines()[0],
                 "environment": "repository flake.lock", "platform": "x86_64-unknown-linux-gnu"},
    "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)",
    "compression": 0, "split_level": 0, "leaf_class": "TLeafObject", "leaf_version": 4,
    "class_versions": {"TLorentzVector": 4, "TVector3": 3, "TObject": 1},
    "expected_rows": [{"p4": [i+0.25, -i-0.5, i+0.75, i+10.5], "p4_unique_id": 17+i,
                       "v3": [-i-0.25, i+0.5, -i-0.75], "v3_unique_id": 23+i,
                       "persisted_bits": 0, "number": i} for i in range(19)],
    "framing": {"entry": "u8 class-name length, name bytes, NUL, independent counted object frame",
                "context": "TBranch Fill/GetEntry reset the buffer map per entry when used; no cross-entry graph transport is admitted",
                "offset_table": "fLast locates u32 (entries+1) followed by absolute buffer offsets and an unused zero slot; last entry ends at fLast"},
    "oracle": "ROOT independently reopens both finalized files and reads every physics member, unique ID, reference bit and scalar",
    "fixtures": fixtures,
}
if mode:
    assert json.loads(manifest_path.read_text())["fixtures"] == fixtures
    print("Pinned ROOT physics event values, indexes and hashes verified")
else:
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
