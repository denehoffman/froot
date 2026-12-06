#!/usr/bin/env python3
"""Verify the pinned ROOT vector producer and independently reopen Rust output."""

import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

DIRECTORY = Path(__file__).resolve().parent
REPOSITORY = DIRECTORY.parents[2]
MANIFEST = DIRECTORY / "manifest.json"
PRODUCER = DIRECTORY / "producer.root"
VERSION = "6.40.04"
REVISION = "1211eda93010f26710eafd527d1e66921bffdf8e"


def root_config(option):
    return subprocess.check_output(["root-config", option], text=True).strip()


def fingerprint(path):
    data = path.read_bytes()
    return {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def main(mode):
    if mode == "--check":
        manifest = json.loads(MANIFEST.read_text())
        assert manifest["producer"]["file"] == fingerprint(PRODUCER)
        return
    if mode not in ("--generate", "--verify"):
        raise SystemExit("usage: verify.py --generate|--verify|--check")
    assert root_config("--version") == VERSION
    with tempfile.TemporaryDirectory(prefix="froot-lorentz-vectors-") as temporary:
        temporary = Path(temporary)
        dictionary = temporary / "dictionary.cxx"
        oracle = temporary / "oracle"
        subprocess.run(
            ["rootcling", "-f", dictionary, DIRECTORY / "PhysicsVector.h", DIRECTORY / "LinkDef.h"],
            cwd=temporary, check=True,
        )
        subprocess.run(
            ["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "oracle.cxx", dictionary,
             "-o", oracle, *shlex.split(root_config("--libs"))],
            cwd=temporary, check=True,
        )
        if mode == "--generate":
            subprocess.run([oracle, "generate", PRODUCER], check=True, stdout=subprocess.DEVNULL)
        producer_layout = subprocess.check_output([oracle, "producer", PRODUCER], text=True).splitlines()
        subprocess.run(
            ["cargo", "test", "--locked", "--offline", "--no-default-features", "--test",
             "ttree_lorentz_vectors", "writes_physics_vectors_through_explicit_targets"],
            cwd=REPOSITORY, env={**os.environ, "FROOT_LORENTZ_VECTOR_OUTPUT": str(temporary)},
            check=True,
        )
        outputs = {}
        for kind in ("tree", "object"):
            path = temporary / f"{kind}.root"
            layout = subprocess.check_output([oracle, kind, path], text=True).splitlines()
            outputs[kind] = {"file": fingerprint(path), "layout": layout}
    observed = {
        "root_version": VERSION,
        "source_revision": REVISION,
        "environment": "repository flake.lock",
        "producer": {"file": fingerprint(PRODUCER), "layout": producer_layout},
        "output": outputs,
    }
    if mode == "--generate":
        MANIFEST.write_text(json.dumps(observed, indent=2) + "\n")
    else:
        assert json.loads(MANIFEST.read_text()) == observed
    print("Pinned ROOT verified objectwise vector branches, standalone vectors, and every physics value")


if __name__ == "__main__":
    main(sys.argv[1])
