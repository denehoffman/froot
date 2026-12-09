#!/usr/bin/env python3
"""Verify mixed TTree and RNTuple output using pinned ROOT."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
VERSION = "6.40.04"


def root_config(option):
    return subprocess.check_output(["root-config", option], text=True).strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("record", "verify"))
    mode = parser.parse_args().mode
    assert root_config("--version") == VERSION
    evidence = {"root_version": VERSION, "environment": "repository flake.lock",
                "source_revision": "1211eda93010f26710eafd527d1e66921bffdf8e", "output": {}}
    with tempfile.TemporaryDirectory(prefix="froot-mixed-rntuple-") as temporary:
        directory = Path(temporary)
        oracle = directory / "oracle"
        subprocess.run(["c++", *shlex.split(root_config("--cflags")), HERE / "oracle.cxx",
                        "-o", oracle, *shlex.split(root_config("--libs"))], check=True)
        subprocess.run(["cargo", "test", "--locked", "--offline", "--no-default-features", "--features", "zlib",
                        "--test", "mixed_rntuple_writer"], cwd=HERE.parents[2],
                       env={**os.environ, "FROOT_MIXED_OUTPUT_DIR": temporary}, check=True)
        for profile in ("raw", "zlib", "cycles"):
            path = directory / f"{profile}.root"
            layout = subprocess.check_output([oracle, path, profile], text=True).splitlines()
            data = path.read_bytes()
            evidence["output"][profile] = {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(),
                                            "layout": layout}
    manifest = HERE / "manifest.json"
    if mode == "record":
        manifest.write_text(json.dumps(evidence, indent=2) + "\n")
    else:
        assert json.loads(manifest.read_text()) == evidence
    print("ROOT verified mixed cycles, UserInfo, native and streamed values, and hidden attributes")


if __name__ == "__main__":
    main()
