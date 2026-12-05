#!/usr/bin/env python3
"""Verify the pinned ROOT native choices fixture and froot output."""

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
    lines = subprocess.check_output([oracle, mode, path], text=True).splitlines()
    pages = sorted(line for line in lines if line.startswith("page "))
    return {
        **fingerprint(path),
        "fields": [line for line in lines if line.startswith("field ")],
        "encodings": [line for line in lines if line.startswith("encoding ")],
        "switches": sorted(line for line in lines if line.startswith("switch ")),
        "columns": sorted(line for line in lines if line.startswith("column ")),
        "page_inventory_sha256": hashlib.sha256("\n".join(pages).encode()).hexdigest(),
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
    with tempfile.TemporaryDirectory(prefix="froot-rntuple-choices-") as temporary:
        oracle = Path(temporary) / "oracle"
        output = Path(temporary) / "written.root"
        subprocess.run(
            ["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "oracle.cxx",
             "-o", oracle, *shlex.split(root_config("--libs"))],
            check=True,
        )
        if mode == "--generate":
            subprocess.run([oracle, "generate", PRODUCER], check=True)
        observed["producer"] = inspect(oracle, PRODUCER, "producer")
        subprocess.run(
            ["cargo", "test", "--locked", "--offline", "--no-default-features",
             "--test", "rntuple_choices", "writes_native_choices_with_explicit_valueless_switches"],
            cwd=REPOSITORY,
            env={**os.environ, "FROOT_RNTUPLE_CHOICE_OUTPUT": str(output)},
            check=True,
        )
        observed["written"] = inspect(oracle, output, "written")
    if mode == "--verify":
        assert json.loads(MANIFEST.read_text()) == observed
    else:
        MANIFEST.write_text(json.dumps(observed, indent=2) + "\n")
    print("Pinned ROOT verified optionals, variant alternatives, exact bits and valueless switches")


if __name__ == "__main__":
    main(sys.argv[1])
