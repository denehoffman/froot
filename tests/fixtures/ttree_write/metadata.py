#!/usr/bin/env python3
"""Export pinned declarations; --verify compares without changing tracked files."""
from pathlib import Path
import hashlib
import json
import shlex
import subprocess
import sys
import tempfile

directory = Path(__file__).resolve().parent
root = directory.parents[2]
reference = root / "tests/fixtures/ttree_i32/events.root"
target = root / "src/writer/builtin_metadata.rs"
manifest_path = directory / "metadata-manifest.json"
mode = sys.argv[1:]

def digest(path):
    data = path.read_bytes()
    return {"path": str(path.relative_to(root)), "size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}

if mode == ["--check"]:
    manifest = json.loads(manifest_path.read_text())
    if manifest["reference"] != digest(reference) or manifest["declarations"] != digest(target):
        raise SystemExit("Metadata reference/declaration hash differs")
    print("Built-in declaration and producer fixture hashes verified without ROOT")
    raise SystemExit(0)
if mode not in ([], ["--verify"]):
    raise SystemExit("usage: metadata.py [--check|--verify]")

def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()

if config("--version") != "6.40.04":
    raise SystemExit("Pinned ROOT 6.40.04 required")
with tempfile.TemporaryDirectory(prefix="froot-metadata-") as temporary:
    executable = Path(temporary) / "metadata"
    candidate = Path(temporary) / "declarations.rs"
    subprocess.run(["c++", *shlex.split(config("--cflags")), str(directory / "metadata.cxx"),
                    "-o", str(executable), *shlex.split(config("--libs"))], check=True)
    subprocess.run([str(executable), str(reference), str(candidate)], check=True)
    subprocess.run(["rustfmt", str(candidate)], check=True)
    data = candidate.read_bytes()
    if mode:
        if target.read_bytes() != data:
            raise SystemExit("Pinned ROOT class declarations differ")
    else:
        target.write_bytes(data)
manifest = {"producer": {"root_version": config("--version"), "prefix": config("--prefix"),
                         "features": config("--features"), "cflags": config("--cflags"),
                         "compiler": subprocess.check_output(["c++", "--version"], text=True).splitlines()[0],
                         "platform": "x86_64-unknown-linux-gnu", "environment": "repository flake.lock"},
            "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)",
            "reference": digest(reference), "declarations": digest(target),
            "encoding": "Rust runtime writes framing, strings, counts, references and finalization; table contains only built-in class declarations"}
if mode:
    committed = json.loads(manifest_path.read_text())
    if committed["reference"] != manifest["reference"] or committed["declarations"] != manifest["declarations"]:
        raise SystemExit("Metadata provenance hashes differ")
    print("Pinned ROOT class declarations and provenance verified")
else:
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
