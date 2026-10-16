#!/usr/bin/env python3
"""Fresh Rust physics outputs and pinned ROOT readback; --check is ROOT-free."""
from pathlib import Path
import hashlib
import json
import shlex
import subprocess
import sys
import tempfile

directory = Path(__file__).resolve().parent
root = directory.parents[2]
manifest_path = directory / "output-manifest.json"
mode = sys.argv[1:]
def digest(path):
    data = path.read_bytes()
    return {"path": str(path.relative_to(root)), "size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}
inputs = [root / "tests/fixtures/physics/physics.root", root / "tests/fixtures/physics_events/events.root"]
if mode == ["--check"]:
    assert json.loads(manifest_path.read_text())["inputs"] == [digest(path) for path in inputs]
    print("Physics output qualification input hashes verified without ROOT")
    raise SystemExit(0)
if mode not in ([], ["--verify"]): raise SystemExit("usage: verify.py [--check|--verify]")
def config(flag): return subprocess.check_output(["root-config", flag], text=True).strip()
assert config("--version") == "6.40.04"
outputs = []
with tempfile.TemporaryDirectory(prefix="froot-physics-output-") as temporary:
    temporary = Path(temporary)
    executable = temporary / "verify"
    subprocess.run(["c++", *shlex.split(config("--cflags")), str(directory / "verify.cxx"), "-o", str(executable), *shlex.split(config("--libs"))], check=True)
    cases = [("object", name, 1, "buffer") for name in ("p4", "v3")]
    cases += [("tree", name, count, flush) for name in ("p4", "v3") for count, flush in ((0, "buffer"), (19, "buffer"), (19, "flush"))]
    for number,(kind,name,count,flush) in enumerate(cases):
        path = temporary / f"output-{number}.root"
        subprocess.run(["cargo", "run", "--locked", "--quiet", "--example", "write_physics", "--", str(path), kind, name, str(count), flush], cwd=root, check=True)
        subprocess.run([str(executable), str(path), kind, name, str(count), flush], check=True)
        data = path.read_bytes()
        outputs.append({"kind": kind, "field": name, "entries": count, "flush": flush, "basket_entries": 7, "append_entries": 5, "size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()})
manifest = {"root_version": config("--version"), "root_prefix": config("--prefix"), "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)", "environment": "repository flake.lock", "platform": "x86_64-unknown-linux-gnu", "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(), "format": {"file": 64004, "compression": 0, "branch_object": 1, "leaf_object": 4, "TLorentzVector": 4, "TVector3": 3, "TObject": 1}, "inputs": [digest(path) for path in inputs], "oracle": "ROOT reopens complete files without recovery and verifies every physics member, nested/base identity, signed zero, declared version/checksum and entry", "outputs": outputs}
if mode:
    assert json.loads(manifest_path.read_text())["outputs"] == outputs
else:
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
print("Pinned ROOT verified eight fresh standalone/unsplit physics output profiles")
