#!/usr/bin/env python3
"""Verify unequal-basket projections and mapped writer output with pinned ROOT."""
import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

directory = Path(__file__).resolve().parent
repo = directory.parents[2]
fixture = directory / "events.root"
manifest = directory / "manifest.json"


def command(*args, **kwargs):
    return subprocess.check_output(args, text=True, **kwargs).splitlines()


def config(flag):
    value, = command("root-config", flag)
    return value


def fingerprint(path):
    data = path.read_bytes()
    return {"file": path.name, "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def main(mode):
    if mode == "--check":
        assert json.loads(manifest.read_text())["producer"] == fingerprint(fixture)
        print("Projection producer hash verified without ROOT")
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    assert config("--version") == "6.40.04"
    with tempfile.TemporaryDirectory(prefix="froot-ttree-projection-") as temporary:
        build = Path(temporary)
        oracle = build / "producer"
        command("c++", *shlex.split(config("--cflags")), directory / "producer.cxx",
                "-o", oracle, *shlex.split(config("--libs")), "-lPhysics")
        if mode == "--generate":
            command(oracle, "generate", fixture.relative_to(repo), cwd=repo)
        branches = {}
        for line in command(oracle, "verify", fixture):
            name, seek, size, first, last = line.split()
            branches.setdefault(name, []).append({
                "seek": int(seek), "bytes": int(size), "entries": [int(first), int(last)],
            })
        assert [item["entries"][1] for item in branches["x"]] == [512, 1280, 2048]
        assert [item["entries"][1] for item in branches["y"]] == [768, 1792, 2048]
        output = build / "projected.root"
        command("cargo", "test", "--locked", "--test", "ttree_projection",
                "nested_record_and_sequence_handles_belong_to_the_projection_schema",
                cwd=repo, env={**os.environ, "FROOT_PROJECTION_FIXTURE_OUTPUT": str(output)})
        command(oracle, "verify-output", output)
        converted = build / "converted.root"
        text = build / "converted-text.root"
        command("cargo", "test", "--locked", "--offline", "--test", "ttree_conversions", cwd=repo,
                env={**os.environ, "FROOT_CONVERSION_FIXTURE_OUTPUT": str(converted),
                     "FROOT_CONVERSION_TEXT_OUTPUT": str(text)})
        command(oracle, "verify-converted", converted)
        command(oracle, "verify-text", text)
        result = {
            "root_version": config("--version"),
            "root_prefix": config("--prefix"),
            "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)",
            "environment": "repository flake.lock",
            "producer": fingerprint(fixture),
            "basket_indexes": branches,
            "mutations": {"second_y_self_seek_last_byte": branches["y"][1]["seek"] + 25},
            "writer": fingerprint(output),
            "mapped_writers": [fingerprint(converted), fingerprint(text)],
        }
    if mode == "--verify":
        assert json.loads(manifest.read_text()) == result
    else:
        manifest.write_text(json.dumps(result, indent=2) + "\n")
    print("Pinned ROOT verified source baskets and rows, projected records, flattened leaves, and mapped text")


if __name__ == "__main__":
    main(sys.argv[1])
