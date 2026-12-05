#!/usr/bin/env python3
"""Regenerate or independently verify the pinned ROOT native i32 page fixtures."""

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
PROFILES = ("checksummed", "unchecked")


def root_config(option):
    return subprocess.check_output(["root-config", option], text=True).strip()


def fingerprint(path):
    data = path.read_bytes()
    return {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def main(mode):
    if mode == "--check":
        manifest = json.loads(MANIFEST.read_text())
        for profile in PROFILES:
            for extension in ("root", "pages"):
                name = f"{profile}.{extension}"
                assert fingerprint(DIRECTORY / name) == manifest["files"][name]
        return
    if mode not in ("--generate", "--verify"):
        raise SystemExit("usage: verify.py --generate|--verify|--check")
    assert root_config("--version") == VERSION
    files = {}
    with tempfile.TemporaryDirectory(prefix="froot-rntuple-i32-") as temporary:
        oracle = Path(temporary) / "oracle"
        subprocess.run(["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "producer.cxx",
                        "-o", oracle, *shlex.split(root_config("--libs"))], check=True)
        for profile in PROFILES:
            root = DIRECTORY / f"{profile}.root"
            inventory = DIRECTORY / f"{profile}.pages"
            if mode == "--generate":
                subprocess.run([oracle, "generate", root, profile], check=True)
            pages = subprocess.check_output([oracle, "inspect", root, profile], text=True).splitlines()
            pages.sort(key=lambda line: tuple(map(int, line.split()[:3])))
            observed = "\n".join(pages) + "\n"
            if mode == "--generate":
                inventory.write_text(observed)
            else:
                assert inventory.read_text() == observed
            for path in (root, inventory):
                files[path.name] = fingerprint(path)
    result = {"root_version": VERSION, "environment": "repository flake.lock",
              "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)", "files": files}
    if mode == "--generate":
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    else:
        assert json.loads(MANIFEST.read_text()) == result
    print("Pinned ROOT verified native signed i32 values, page extents, cluster boundaries and checksum flags")


if __name__ == "__main__":
    main(sys.argv[1])
