#!/usr/bin/env python3
"""Verify fresh Rust RNTuple files with the pinned independent ROOT reader."""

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
VERSION = "6.40.04"


def root_config(option):
    return subprocess.check_output(["root-config", option], text=True).strip()


def main(mode):
    if mode not in ("--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --record-layout|--verify")
    assert root_config("--version") == VERSION
    profiles = {}
    with tempfile.TemporaryDirectory(prefix="froot-rntuple-write-") as temporary:
        temporary = Path(temporary)
        oracle = temporary / "oracle"
        subprocess.run(["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "oracle.cxx",
                        "-o", oracle, *shlex.split(root_config("--libs"))], check=True)
        subprocess.run(["cargo", "test", "--locked", "--offline", "--no-default-features", "--test",
                        "rntuple_write", "finalizes_incremental_and_empty_native_i32_output"],
                       cwd=REPOSITORY, env={**os.environ, "FROOT_RNTUPLE_WRITE_OUTPUT": str(temporary)}, check=True)
        subprocess.run(["cargo", "test", "--locked", "--offline", "--no-default-features", "--features", "zlib",
                        "--test", "rntuple_write", "writes_"],
                       cwd=REPOSITORY, env={**os.environ, "FROOT_RNTUPLE_WRITE_OUTPUT": str(temporary)}, check=True)
        for profile in ("incremental", "empty", "zlib", "zlib-multiblock"):
            path = temporary / f"{profile}.root"
            data = path.read_bytes()
            lines = subprocess.check_output([oracle, path, profile], text=True).splitlines()
            pages = sorted(lines[2:], key=lambda line: (int(line.split()[1]), int(line.split()[3])))
            profiles[profile] = {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(),
                                 "layout": lines[:2] + pages}
        # The accelerated encoder can produce different zlib bytes. Check
        # the same page boundaries, block counts and values through ROOT.
        accelerated = temporary / "libdeflate"
        accelerated.mkdir()
        subprocess.run(["cargo", "test", "--locked", "--offline", "--no-default-features",
                        "--features", "libdeflate", "--test", "rntuple_write", "writes_"],
                       cwd=REPOSITORY, env={**os.environ, "FROOT_RNTUPLE_WRITE_OUTPUT": str(accelerated)},
                       check=True)
        for profile in ("zlib", "zlib-multiblock"):
            subprocess.run([oracle, accelerated / f"{profile}.root", profile], check=True)
    result = {"root_version": VERSION, "environment": "repository flake.lock",
              "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)", "output": profiles}
    if mode == "--record-layout":
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    else:
        assert json.loads(MANIFEST.read_text()) == result
    print("Pinned ROOT read every native i32 value and verified column encoding, pages, checksums, and empty output")


if __name__ == "__main__":
    main(sys.argv[1])
