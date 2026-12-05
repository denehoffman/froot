#!/usr/bin/env python3
"""Verify a pinned ROOT input and fresh froot native scalar and fixed array output."""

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


def root_config(option):
    return subprocess.check_output(["root-config", option], text=True).strip()


def fingerprint(path):
    data = path.read_bytes()
    return {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def inspect(executable, mode, path):
    observed = subprocess.check_output([executable, mode, path], text=True).splitlines()
    columns = [line for line in observed if line.startswith("column ")]
    pages = sorted(tuple(map(int, line.split()[1:])) for line in observed if line.startswith("page "))
    counts = [sum(page[1] == column for page in pages) for column in range(len(columns))]
    assert all(count >= 2 for count in counts)
    if mode == "producer":
        # At least one matrix page cuts through an event's six scalar elements.
        assert any(page[1] == 11 and page[2] % 6 != 0 for page in pages)
    inventory = "\n".join(" ".join(map(str, page)) for page in pages).encode()
    return {**fingerprint(path), "columns": columns, "pages_per_column": counts,
            "page_inventory_sha256": hashlib.sha256(inventory).hexdigest()}


def main(mode):
    if mode == "--check":
        expected = json.loads(MANIFEST.read_text())["producer"]
        assert all(expected[key] == value for key, value in fingerprint(PRODUCER).items())
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    assert root_config("--version") == VERSION
    with tempfile.TemporaryDirectory(prefix="froot-rntuple-native-") as temporary:
        temporary = Path(temporary)
        oracle = temporary / "oracle"
        output = temporary / "written.root"
        subprocess.run(["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "oracle.cxx",
                        "-o", oracle, *shlex.split(root_config("--libs"))], check=True)
        if mode == "--generate":
            subprocess.run([oracle, "generate", PRODUCER], check=True)
        producer = inspect(oracle, "producer", PRODUCER)
        subprocess.run(["cargo", "test", "--locked", "--offline", "--no-default-features", "--test",
                        "rntuple_native", "writes_all_native_fields_under_one_fixed_schema"],
                       cwd=REPOSITORY, env={**os.environ, "FROOT_RNTUPLE_NATIVE_OUTPUT": str(output)}, check=True)
        written = inspect(oracle, "writer", output)
    result = {"root_version": VERSION, "environment": "repository flake.lock",
              "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)",
              "producer": producer, "writer": written}
    if mode in ("--generate", "--record-layout"):
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    else:
        assert json.loads(MANIFEST.read_text()) == result
    print("Pinned ROOT verified native shapes, encodings and exact scalar bits in both directions")


if __name__ == "__main__":
    main(sys.argv[1])
