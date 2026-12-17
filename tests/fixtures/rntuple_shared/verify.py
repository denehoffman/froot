#!/usr/bin/env python3
"""Verify a producer file with merged pages and projected fields."""

import argparse
import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import tempfile

DIRECTORY = Path(__file__).resolve().parent
VERSION = "6.40.04"


def fingerprint(path):
    data = path.read_bytes()
    return {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def root_config(option):
    return subprocess.check_output(["root-config", option], text=True).strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("generate", "verify", "check"))
    mode = parser.parse_args().mode
    producer = DIRECTORY / "producer.root"
    inventory = DIRECTORY / "producer.layout"
    manifest = DIRECTORY / "manifest.json"
    if mode != "check":
        assert root_config("--version") == VERSION
        with tempfile.TemporaryDirectory(prefix="froot-rntuple-shared-") as temporary:
            oracle = Path(temporary) / "oracle"
            subprocess.run(["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "oracle.cxx",
                            "-o", oracle, *shlex.split(root_config("--libs"))], check=True)
            if mode == "generate":
                subprocess.run([oracle, "generate", producer], check=True)
            layout = subprocess.check_output([oracle, "inspect", producer], text=True)
            if mode == "generate":
                inventory.write_text(layout)
            else:
                assert inventory.read_text() == layout
    record = {"root_version": VERSION, "environment": "repository flake.lock",
              "source_revision": "1211eda93010f26710eafd527d1e66921bffdf8e",
              "producer": fingerprint(producer), "inventory": fingerprint(inventory)}
    if mode == "generate":
        manifest.write_text(json.dumps(record, indent=2) + "\n")
    else:
        assert json.loads(manifest.read_text()) == record
    print("Verified merged locators, exact values, and both ROOT projected fields")


if __name__ == "__main__":
    main()
