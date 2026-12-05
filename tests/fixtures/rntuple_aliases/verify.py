#!/usr/bin/env python3
"""Verify ROOT-produced aliases and representation switches."""

import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

DIRECTORY = Path(__file__).resolve().parent
MANIFEST = DIRECTORY / "manifest.json"
VERSION = "6.40.04"
REVISION = "1211eda93010f26710eafd527d1e66921bffdf8e"
PRODUCER = DIRECTORY / "producer.root"


def root_config(option):
    return subprocess.check_output(["root-config", option], text=True).strip()


def fingerprint(path):
    data = path.read_bytes()
    return {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def inspect(oracle, path):
    lines = subprocess.check_output([oracle, "inspect", path], text=True).splitlines()
    pages = sorted(line for line in lines if line.startswith("page "))
    return {
        **fingerprint(path),
        "encodings": [line for line in lines if line.startswith("encoding ")],
        "columns": sorted(line for line in lines if line.startswith("column ")),
        "page_count": len(pages),
        "page_inventory_sha256": hashlib.sha256("\n".join(pages).encode()).hexdigest(),
        "projections": [line for line in lines if line.startswith("projection ")],
        "aliases": [line for line in lines if line.startswith("alias ")],
    }


def main(mode):
    if mode == "--check":
        saved = json.loads(MANIFEST.read_text())["producer"]
        assert all(saved[key] == value for key, value in fingerprint(PRODUCER).items())
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")

    assert root_config("--version") == VERSION
    observed = {
        "root_version": VERSION,
        "source_revision": REVISION,
        "environment": "repository flake.lock",
    }
    with tempfile.TemporaryDirectory(prefix="froot-rntuple-aliases-") as temporary:
        oracle = Path(temporary) / "oracle"
        subprocess.run(
            ["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "oracle.cxx",
             "-o", oracle, *shlex.split(root_config("--libs"))],
            check=True,
        )
        if mode == "--generate":
            subprocess.run([oracle, "generate", PRODUCER], check=True)
        observed["producer"] = inspect(oracle, PRODUCER)
    if mode == "--verify":
        assert json.loads(MANIFEST.read_text()) == observed
    else:
        MANIFEST.write_text(json.dumps(observed, indent=2) + "\n")
    print("Pinned ROOT verified stored projections, shared columns, and per-cluster representation switches")


if __name__ == "__main__":
    main(sys.argv[1])
