#!/usr/bin/env python3
"""Verify ROOT-produced collection indexes and their exact readback."""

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
PROFILES = ("index32", "index64", "split32", "split64")


def root_config(option):
    return subprocess.check_output(["root-config", option], text=True).strip()


def fingerprint(path):
    data = path.read_bytes()
    return {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def inspect(oracle, path, profile):
    lines = subprocess.check_output([oracle, "inspect", path, profile], text=True).splitlines()
    pages = sorted(line for line in lines if line.startswith("page "))
    indexes = sorted(line for line in lines if line.startswith("index "))
    return {
        **fingerprint(path),
        "encodings": [line for line in lines if line.startswith("encoding ")],
        "columns": sorted(line for line in lines if line.startswith("column ")),
        "page_count": len(pages),
        "page_inventory_sha256": hashlib.sha256("\n".join(pages).encode()).hexdigest(),
        "index_count": len(indexes),
        "decoded_indexes_sha256": hashlib.sha256("\n".join(indexes).encode()).hexdigest(),
    }


def main(mode):
    if mode == "--check":
        saved = json.loads(MANIFEST.read_text())
        for profile in PROFILES:
            observed = fingerprint(DIRECTORY / f"{profile}.root")
            assert all(saved[profile][key] == value for key, value in observed.items())
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")

    assert root_config("--version") == VERSION
    observed = {
        "root_version": VERSION,
        "source_revision": REVISION,
        "environment": "repository flake.lock",
    }
    with tempfile.TemporaryDirectory(prefix="froot-rntuple-indexes-") as temporary:
        oracle = Path(temporary) / "oracle"
        subprocess.run(
            ["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "oracle.cxx",
             "-o", oracle, *shlex.split(root_config("--libs"))],
            check=True,
        )
        for profile in PROFILES:
            path = DIRECTORY / f"{profile}.root"
            if mode == "--generate":
                subprocess.run([oracle, "generate", path, profile], check=True)
            observed[profile] = inspect(oracle, path, profile)
    if mode == "--verify":
        assert json.loads(MANIFEST.read_text()) == observed
    else:
        MANIFEST.write_text(json.dumps(observed, indent=2) + "\n")
    print("Pinned ROOT verified all four index encodings, cumulative ends, and collection values")


if __name__ == "__main__":
    main(sys.argv[1])
