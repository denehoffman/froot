#!/usr/bin/env python3
"""Verify objectwise RNTuple clones against pinned ROOT."""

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


def inspect(oracle, path, mode):
    layout = subprocess.check_output([oracle, mode, path], text=True).splitlines()
    return {**fingerprint(path), "layout": layout}


def main(mode):
    if mode == "--check":
        saved = json.loads(MANIFEST.read_text())["producer"]
        assert all(saved[key] == value for key, value in fingerprint(PRODUCER).items())
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    assert root_config("--version") == VERSION
    with tempfile.TemporaryDirectory(prefix="froot-rntuple-clones-") as temporary:
        temporary = Path(temporary)
        oracle = temporary / "oracle"
        p4 = temporary / "p4.root"
        v3 = temporary / "v3.root"
        subprocess.run(
            ["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "oracle.cxx",
             "-o", oracle, *shlex.split(root_config("--libs"))],
            check=True,
        )
        producer = inspect(oracle, PRODUCER, "generate" if mode == "--generate" else "producer")
        subprocess.run(
            ["cargo", "test", "--locked", "--offline", "--no-default-features", "--test",
             "rntuple_clones", "writes_objectwise_collections_with_the_explicit_slot_class"],
            cwd=REPOSITORY,
            env={**os.environ, "FROOT_RNTUPLE_CLONES_P4": str(p4), "FROOT_RNTUPLE_CLONES_V3": str(v3)},
            check=True,
        )
        result = {
            "root_version": VERSION,
            "source_revision": REVISION,
            "environment": "repository flake.lock",
            "producer": producer,
            "written_p4": inspect(oracle, p4, "written-p4"),
            "written_v3": inspect(oracle, v3, "written-v3"),
        }
    if mode == "--verify":
        assert json.loads(MANIFEST.read_text()) == result
    else:
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    print("Pinned ROOT verified objectwise clone declarations, slot validity, extent, and every value")


if __name__ == "__main__":
    main(sys.argv[1])
