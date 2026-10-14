#!/usr/bin/env python3
"""Pinned producer/readback; --check requires only Python, never ROOT."""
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
    manifest = json.loads(manifest_path.read_text())
    data = (directory / "physics.root").read_bytes()
    assert len(data) == manifest["size_bytes"]
    assert hashlib.sha256(data).hexdigest() == manifest["sha256"]
    print("Physics producer fixture hash verified without ROOT")
    raise SystemExit(0)
if mode not in ([], ["--verify"]):
    raise SystemExit("usage: generate.py [--check|--verify]")

def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()

assert config("--version") == "6.40.04"
with tempfile.TemporaryDirectory(prefix="froot-physics-") as temporary:
    executable = Path(temporary) / "producer"
    subprocess.run(["c++", *shlex.split(config("--cflags")), str(directory / "producer.cxx"),
                    "-o", str(executable), *shlex.split(config("--libs"))], check=True)
    subprocess.run([str(executable), "verify" if mode else "generate"], cwd=directory, check=True)
inventory = directory / "inventory.json"
observed = json.loads(inventory.read_text())
inventory.unlink()
data = (directory / "physics.root").read_bytes()
manifest = {
    "producer": {"root_version": config("--version"), "prefix": config("--prefix"),
                 "features": config("--features"), "cflags": config("--cflags"),
                 "compiler": subprocess.check_output(["c++", "--version"], text=True).splitlines()[0],
                 "environment": "repository flake.lock", "platform": "x86_64-unknown-linux-gnu"},
    "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)",
    "compression": 0, "path": "physics.root", "size_bytes": len(data),
    "sha256": hashlib.sha256(data).hexdigest(), **observed,
    "expected": {"p4": {"fP": [1.25, -2.5, 3.75], "fE": 10.5, "unique_id": 17},
                 "v3": {"xyz": ["negative zero", 2.0, -3.0], "unique_id": 23}},
    "framing": {"p4_bytes": 64, "v3_bytes": 40, "p4_nested_vector_offset": 16,
                "standard_frame": "u32 byte count (0x40000000) then u16 independent class version",
                "tobject": "uncounted u16 version 1, u32 unique ID, u32 persisted bits; no StreamerInfo in this file"},
    "oracle": "producer.cxx reopens without recovery, reads every value and inventories actual on-file StreamerInfo",
}
if mode:
    previous = json.loads(manifest_path.read_text())
    assert all(previous[k] == manifest[k] for k in ("keys", "classes", "sha256", "size_bytes"))
    print("Pinned ROOT physics values, catalog and fixture hash verified")
else:
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
