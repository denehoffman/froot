#!/usr/bin/env python3
"""Regenerate or independently verify the pinned ROOT RNTuple inputs."""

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
PROFILES = ("mixed-raw", "compressed")


def root_config(option):
    return subprocess.check_output(["root-config", option], text=True).strip()


def fingerprint(path):
    data = path.read_bytes()
    return {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def main(mode):
    if mode == "--check":
        manifest = json.loads(MANIFEST.read_text())
        for profile in PROFILES:
            actual = fingerprint(DIRECTORY / f"{profile}.root")
            assert all(manifest["files"][profile][key] == value for key, value in actual.items())
        return
    if mode not in ("--generate", "--verify"):
        raise SystemExit("usage: verify.py --generate|--verify|--check")
    assert root_config("--version") == VERSION
    files = {}
    with tempfile.TemporaryDirectory(prefix="froot-rntuple-") as temporary:
        oracle = Path(temporary) / "oracle"
        subprocess.run(["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "producer.cxx",
                        "-o", oracle, *shlex.split(root_config("--libs"))], check=True)
        for profile in PROFILES:
            path = DIRECTORY / f"{profile}.root"
            if mode == "--generate":
                subprocess.run([oracle, "generate", path, profile], check=True)
            files[profile] = {**fingerprint(path), "inventory": subprocess.check_output(
                [oracle, "inspect", path, profile], text=True).splitlines()}
    result = {"root_version": VERSION, "environment": "repository flake.lock",
              "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)", "files": files}
    if mode == "--generate":
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    else:
        assert json.loads(MANIFEST.read_text()) == result
    print("Pinned ROOT verified RNTuple anchors, schemas, column mappings, groups and readback")


if __name__ == "__main__":
    main(sys.argv[1])
