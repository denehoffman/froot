#!/usr/bin/env python3
"""Generate and verify RNTuple codec fixtures with ROOT 6.40.04."""

import argparse
import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import tempfile

DIRECTORY = Path(__file__).resolve().parent
PROFILES = {"raw": (0, None), "zlib": (104, b"ZL"), "lz4": (404, b"L4"),
            "zstd": (505, b"ZS"), "xz": (204, b"XZ")}
VERSION = "6.40.04"


def fingerprint(data):
    return {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def root_config(option):
    return subprocess.check_output(["root-config", option], text=True).strip()


def inspect(oracle, path, settings, tag):
    lines = subprocess.check_output([oracle, "inspect", path, str(settings)], text=True).splitlines()
    data = path.read_bytes()
    compressed = {kind: 0 for kind in ("header", "footer", "list", "page")}
    for line in lines:
        kind, *values = line.split()
        if kind == "page":
            _, _, count, offset, stored = map(int, values)
            unpacked = 4 * count
        else:
            offset, stored, unpacked = map(int, values)
        if stored < unpacked:
            assert tag and data[offset:offset + 2] == tag, line
            compressed[kind] += 1
        else:
            assert stored == unpacked, line
    if tag:
        assert all(compressed.values()), compressed
    return "\n".join(sorted(lines)) + "\n", compressed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("generate", "verify", "check"))
    mode = parser.parse_args().mode
    manifest = DIRECTORY / "manifest.json"
    if mode == "check":
        recorded = json.loads(manifest.read_text())
        for name in PROFILES:
            for extension in ("root", "layout"):
                assert fingerprint((DIRECTORY / f"{name}.{extension}").read_bytes()) == recorded["profiles"][name][extension]
        return

    assert root_config("--version") == VERSION
    result = {"root_version": VERSION, "environment": "repository flake.lock",
              "source_revision": "1211eda93010f26710eafd527d1e66921bffdf8e", "profiles": {}}
    with tempfile.TemporaryDirectory(prefix="froot-rntuple-codecs-") as directory:
        oracle = Path(directory) / "oracle"
        subprocess.run(["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "oracle.cxx",
                        "-o", oracle, *shlex.split(root_config("--libs"))], check=True)
        for name, (settings, tag) in PROFILES.items():
            path = DIRECTORY / f"{name}.root"
            inventory = DIRECTORY / f"{name}.layout"
            if mode == "generate":
                subprocess.run([oracle, "generate", path, str(settings)], check=True)
            layout, compressed = inspect(oracle, path, settings, tag)
            if mode == "generate":
                inventory.write_text(layout)
            else:
                assert inventory.read_text() == layout
            result["profiles"][name] = {"settings": settings, "compressed": compressed,
                                        "root": fingerprint(path.read_bytes()),
                                        "layout": fingerprint(inventory.read_bytes())}
    if mode == "generate":
        manifest.write_text(json.dumps(result, indent=2) + "\n")
    else:
        assert json.loads(manifest.read_text()) == result
    print("Pinned ROOT verified five RNTuple codec profiles and their storage extents")


if __name__ == "__main__":
    main()
