#!/usr/bin/env python3
"""Pinned physics declaration export; --check is ROOT-free."""
from pathlib import Path
import hashlib
import json
import shlex
import subprocess
import sys
import tempfile

directory = Path(__file__).resolve().parent
root = directory.parents[2]
reference = root / "tests/fixtures/physics_events/events.root"
target = root / "src/writer/physics_metadata.rs"
manifest_path = directory / "metadata-manifest.json"
mode = sys.argv[1:]
def digest(path):
    data = path.read_bytes()
    return {"path": str(path.relative_to(root)), "size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}
if mode == ["--check"]:
    saved = json.loads(manifest_path.read_text())
    assert saved["reference"] == digest(reference) and saved["declarations"] == digest(target)
    print("Physics writer declarations and producer hashes verified without ROOT")
    raise SystemExit(0)
if mode not in ([], ["--verify"]):
    raise SystemExit("usage: metadata.py [--check|--verify]")
def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()
assert config("--version") == "6.40.04"
with tempfile.TemporaryDirectory(prefix="froot-physics-metadata-") as temporary:
    executable = Path(temporary) / "metadata"
    candidate = Path(temporary) / "declarations.rs"
    subprocess.run(["c++", *shlex.split(config("--cflags")), str(root / "tests/fixtures/ttree_write/metadata.cxx"), "-o", str(executable), *shlex.split(config("--libs"))], check=True)
    subprocess.run([str(executable), str(reference), str(candidate), "TLorentzVector,TVector3,TBranchObject,TLeafObject"], check=True)
    candidate.write_text(candidate.read_text().replace("{Class, Element, Counter}", "{Class, Element}"))
    subprocess.run(["rustfmt", str(candidate)], check=True)
    assert candidate.read_text().count("Class { name:") == 4
    if mode:
        assert target.read_bytes() == candidate.read_bytes()
    else:
        target.write_bytes(candidate.read_bytes())
manifest = {"root_version": config("--version"), "root_prefix": config("--prefix"),
            "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)",
            "environment": "repository flake.lock", "reference": digest(reference), "declarations": digest(target),
            "encoding": "Rust encodes all framing, payloads, references and finalization; table holds only class declarations"}
if mode:
    saved = json.loads(manifest_path.read_text())
    assert saved["reference"] == manifest["reference"] and saved["declarations"] == manifest["declarations"]
else:
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
print("Pinned ROOT physics writer declarations verified")
