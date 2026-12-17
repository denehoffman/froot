#!/usr/bin/env python3
"""Inspect actual split branch and basket metadata with pinned ROOT."""
import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

directory = Path(__file__).resolve().parent
fixture = directory / "events.root"
manifest = directory / "manifest.json"


def command(args):
    return subprocess.check_output([str(arg) for arg in args], text=True).strip("\n")


def config(flag):
    return command(["root-config", flag])


def digest():
    payload = fixture.read_bytes()
    return {"file": fixture.name, "size": len(payload), "sha256": hashlib.sha256(payload).hexdigest()}


def main(mode):
    if mode == "--check":
        assert json.loads(manifest.read_text())["producer_file"] == digest()
        print("Split physics producer hash verified without ROOT")
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    assert config("--version") == "6.40.04"
    with tempfile.TemporaryDirectory(prefix="froot-split-physics-") as temporary:
        producer = Path(temporary) / "producer"
        command(["c++", *shlex.split(config("--cflags")), directory / "producer.cxx",
                 "-o", producer, *shlex.split(config("--libs")), "-lPhysics"])
        if mode == "--generate":
            subprocess.run([producer, "generate", fixture.name], cwd=directory, check=True)
        layout = command([producer, "verify", fixture]).splitlines()
    result = {
        "root_version": config("--version"),
        "root_prefix": config("--prefix"),
        "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)",
        "environment": "repository flake.lock",
        "producer_file": digest(),
        "layout": layout,
    }
    if mode == "--verify":
        assert json.loads(manifest.read_text()) == result
    else:
        manifest.write_text(json.dumps(result, indent=2) + "\n")
    print("Pinned ROOT verified split branch hierarchy, basket indexes, and physics values")


if __name__ == "__main__":
    main(sys.argv[1])
