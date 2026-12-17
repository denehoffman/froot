#!/usr/bin/env python3
"""Verify sparse ROOT and froot files with positions above 4 GiB."""
import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
START = (1 << 32) + 4096
PREFIX = HERE / "source-prefix.bin"
SUFFIX = HERE / "source-suffix.bin"
MANIFEST = HERE / "manifest.json"


def root_config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def inspect(oracle, mode, path):
    output = subprocess.check_output([oracle, mode, path], text=True)
    keys = {
        "before": ("directory", "index", "child", "child_key_version"),
        "after": ("directory", "index", "child", "child_key_version"),
        "file": ("extent", "streamer_info", "index", "early_basket", "late_basket"),
        "modern": ("anchor", "header", "footer"),
    }
    inventory = {}
    for line in output.splitlines():
        label, *values = line.split()
        inventory[label] = dict(zip(keys[label], map(int, values), strict=True))
    with path.open("rb") as file:
        file.seek(4)
        inventory["file"]["version"] = int.from_bytes(file.read(4), "big")
    assert path.stat().st_blocks * 512 < 4 * 1024 * 1024, "workload must stay sparse"
    return inventory


def capture_source(path, inventory):
    with path.open("rb") as source:
        prefix = source.read(4096)
        source.seek(START)
        suffix = bytearray(source.read())
        # WriteKeys reserves eight undefined bytes at the end of each large
        # index. Preserve the records and normalize only the unused tail.
        for label in ("before", "after", "file"):
            index = inventory[label]["index"] - START
            size = int.from_bytes(suffix[index:index + 4], "big")
            suffix[index + size - 8:index + size] = bytes(8)
    return prefix, bytes(suffix)


def digest(segment):
    return hashlib.sha256(segment).hexdigest()


def main(mode):
    if mode == "--check":
        recorded = json.loads(MANIFEST.read_text())["compact_source"]
        assert recorded["prefix_sha256"] == digest(PREFIX.read_bytes())
        assert recorded["suffix_sha256"] == digest(SUFFIX.read_bytes())
        print("Compact large-file fixture hashes verified")
        return
    if mode not in ("--verify", "--record-layout"):
        raise SystemExit("usage: verify.py --verify|--record-layout|--check")
    assert root_config("--version") == "6.40.04"
    with tempfile.TemporaryDirectory(prefix="froot-large-") as directory:
        directory = Path(directory)
        oracle = directory / "producer"
        source = directory / "source.root"
        padding = directory / "padding.root"
        output = directory / "output.root"
        subprocess.run(
            ["c++", *shlex.split(root_config("--cflags")), HERE / "producer.cxx", "-o", oracle,
             *shlex.split(root_config("--libs"))], check=True,
        )
        # ROOT encodes its fixed reproducible timestamp in local time. The fixture used UTC-6.
        subprocess.run([oracle, "generate", source], check=True, env={**os.environ, "TZ": "CST6"})
        subprocess.run([oracle, "generate-padding", padding], check=True)
        input_layout = inspect(oracle, "verify", source)
        prefix, suffix = capture_source(source, input_layout)
        if mode == "--record-layout":
            PREFIX.write_bytes(prefix)
            SUFFIX.write_bytes(suffix)
        else:
            assert prefix == PREFIX.read_bytes() and suffix == SUFFIX.read_bytes()
        subprocess.run(
            ["cargo", "test", "--locked", "--offline", "--features", "zlib", "--test", "ttree_large"],
            cwd=REPO, check=True, env={
                **os.environ, "FROOT_LARGE_SOURCE": str(source),
                "FROOT_LARGE_PADDING": str(padding), "FROOT_LARGE_OUTPUT": str(output),
            },
        )
        output_layout = inspect(oracle, "verify-writer", output)
    result = {
        "root_version": "6.40.04", "environment": "repository flake.lock",
        "compact_source": {"prefix_sha256": digest(prefix), "suffix_sha256": digest(suffix),
                           "suffix_offset": START},
        "root_output": input_layout, "froot_output": output_layout,
    }
    if mode == "--record-layout":
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    else:
        assert json.loads(MANIFEST.read_text()) == result
    print("ROOT independently verified both sparse files, their mixed-width keys, and baskets above 4 GiB")


if __name__ == "__main__":
    main(sys.argv[1])
