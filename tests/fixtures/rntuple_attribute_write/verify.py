#!/usr/bin/env python3
"""Independently reopen Rust-written attribute links with pinned ROOT."""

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
REVISION = "1211eda93010f26710eafd527d1e66921bffdf8e"


def root_config(option):
    return subprocess.check_output(["root-config", option], text=True).strip()


def main(mode):
    if mode not in ("--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --record-layout|--verify")
    assert root_config("--version") == VERSION
    with tempfile.TemporaryDirectory(prefix="froot-rntuple-attribute-write-") as temporary:
        temporary = Path(temporary)
        oracle = temporary / "oracle"
        output = temporary / "attribute-output.root"
        subprocess.run(
            ["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "oracle.cxx",
             "-o", oracle, *shlex.split(root_config("--libs"))],
            check=True,
        )
        subprocess.run(
            ["cargo", "test", "--locked", "--offline", "--no-default-features", "--test",
             "rntuple_attribute_write", "writes_original_explicit_ranges_through_the_owner"],
            cwd=REPOSITORY, env={**os.environ, "FROOT_RNTUPLE_ATTRIBUTE_WRITE_OUTPUT": str(output)},
            check=True,
        )
        data = output.read_bytes()
        layout = subprocess.check_output([oracle, output], encoding="utf-8").splitlines()
    observed = {
        "root_version": VERSION,
        "source_revision": REVISION,
        "environment": "repository flake.lock",
        "output": {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(), "layout": layout},
    }
    if mode == "--record-layout":
        MANIFEST.write_text(json.dumps(observed, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    else:
        assert json.loads(MANIFEST.read_text(encoding="utf-8")) == observed
    print("Pinned ROOT verified every written attribute row, native value, and link")


if __name__ == "__main__":
    main(sys.argv[1])
