#!/usr/bin/env python3
"""Verify pinned ROOT string fixtures and fresh froot output."""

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
PROFILES = {"producer": "index64", "index32": "index32"}


def root_config(option):
    return subprocess.check_output(["root-config", option], text=True).strip()


def fingerprint(path):
    data = path.read_bytes()
    return {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def inspect(oracle, path, profile):
    observed = subprocess.check_output([oracle, "inspect", path, profile], text=True).splitlines()
    columns = sorted(line for line in observed if line.startswith("column "))
    pages = sorted(line for line in observed if line.startswith("page "))
    return {**fingerprint(path), "encoding": observed[0], "columns": columns,
            "page_inventory_sha256": hashlib.sha256("\n".join(pages).encode()).hexdigest()}


def main(mode):
    if mode == "--check":
        manifest = json.loads(MANIFEST.read_text())
        for name in PROFILES:
            assert all(manifest[name][key] == value for key, value in fingerprint(DIRECTORY / f"{name}.root").items())
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    assert root_config("--version") == VERSION
    result = {"root_version": VERSION, "environment": "repository flake.lock",
              "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)"}
    with tempfile.TemporaryDirectory(prefix="froot-rntuple-strings-") as temporary:
        temporary = Path(temporary)
        oracle = temporary / "oracle"
        output = temporary / "written.root"
        subprocess.run(["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "oracle.cxx",
                        "-o", oracle, *shlex.split(root_config("--libs"))], check=True)
        for name, profile in PROFILES.items():
            source = DIRECTORY / f"{name}.root"
            if mode == "--generate":
                subprocess.run([oracle, "generate", source, profile], check=True)
            result[name] = inspect(oracle, source, profile)
        subprocess.run(["cargo", "test", "--locked", "--offline", "--no-default-features", "--test",
                        "rntuple_strings", "writes_strings_alongside_native_fields_with_explicit_lengths"],
                       cwd=REPOSITORY, env={**os.environ, "FROOT_RNTUPLE_STRING_OUTPUT": str(output)}, check=True)
        result["written"] = inspect(oracle, output, "index64")
    if mode in ("--generate", "--record-layout"):
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    else:
        assert json.loads(MANIFEST.read_text()) == result
    print("Pinned ROOT verified exact std::string bytes, index widths, and page layouts")


if __name__ == "__main__":
    main(sys.argv[1])
