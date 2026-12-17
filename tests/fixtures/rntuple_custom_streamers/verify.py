#!/usr/bin/env python3
"""Verify isolated ROOT custom RNTuple streamers in both version directions."""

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
SHARED = DIRECTORY.parent / "custom_streamers"
MANIFEST = DIRECTORY / "manifest.json"
ROOT_VERSION = "6.40.04"
ROOT_REVISION = "1211eda93010f26710eafd527d1e66921bffdf8e"
VERSIONS = (1, 2)


def command(args, cwd=REPOSITORY):
    return subprocess.check_output([str(arg) for arg in args], cwd=cwd, text=True).strip()


def fingerprint(path):
    data = path.read_bytes()
    return {"file": path.name, "size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def build_oracle(version, build):
    build.mkdir()
    define = f"-DFROOT_RECORD_VERSION={version}"
    dictionary = build / "dictionary.cxx"
    oracle = build / "oracle"
    command(["rootcling", "-f", dictionary, define, SHARED / "ExternalRecord.h",
             SHARED / "LinkDef.h"], build)
    command(["c++", *shlex.split(command(["root-config", "--cflags"])), define,
             "-DFROOT_RNTUPLE_STREAMER_INFO", DIRECTORY / "oracle.cxx",
             SHARED / "ExternalRecord.cxx", dictionary, "-o", oracle,
             *shlex.split(command(["root-config", "--libs"])), "-lPhysics"], build)
    return oracle


def inspect(oracle, path, mode):
    layout = command([oracle, mode, path], oracle.parent).splitlines()
    return {**fingerprint(path), "layout": layout}


def main(mode):
    fixtures = {version: DIRECTORY / f"version-{version}.root" for version in VERSIONS}
    if mode == "--check":
        saved = json.loads(MANIFEST.read_text())["producer_files"]
        for version in VERSIONS:
            assert all(saved[str(version)][key] == value for key, value in fingerprint(fixtures[version]).items())
        return
    if mode not in ("--generate", "--record-outputs", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-outputs|--verify|--check")
    assert command(["root-config", "--version"]) == ROOT_VERSION
    with tempfile.TemporaryDirectory(prefix="froot-rntuple-custom-") as temporary:
        temporary = Path(temporary)
        oracles = {v: build_oracle(v, temporary / f"root-{v}") for v in VERSIONS}
        producers = {
            str(v): inspect(oracles[v], fixtures[v], "generate" if mode == "--generate" else "verify")
            for v in VERSIONS
        }
        outputs = {v: temporary / f"written-{v}.root" for v in VERSIONS}
        subprocess.run(
            ["cargo", "test", "--locked", "--offline", "--no-default-features", "--test",
             "rntuple_custom_streamers", "writes_and_reads_both_explicit_custom_target_versions"],
            cwd=REPOSITORY,
            env={**os.environ, **{f"FROOT_RNTUPLE_CUSTOM_OUTPUT_V{v}": str(outputs[v]) for v in VERSIONS}},
            check=True,
        )
        result = {
            "root_version": ROOT_VERSION,
            "source_revision": ROOT_REVISION,
            "environment": "repository flake.lock",
            "producer_files": producers,
            "written_files": {
                f"{3 - v}_to_{v}": inspect(oracles[v], outputs[v], "verify") for v in VERSIONS
            },
        }
    if mode == "--verify":
        assert json.loads(MANIFEST.read_text()) == result
    else:
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    print("ROOT verified producer and Rust custom RNTuple bodies and dictionaries in both version directions")


if __name__ == "__main__":
    main(sys.argv[1])
