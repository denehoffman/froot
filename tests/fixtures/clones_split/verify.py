#!/usr/bin/env python3
"""Inspect split clones counters, member branches, baskets and values with pinned ROOT."""
import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

directory = Path(__file__).resolve().parent
fixture = directory / "events.root"
manifest = directory / "manifest.json"
lengths = [0, 3, 1, 5, 0, 0, 4, 1, 0, 6, 2, 1]


def command(args):
    return subprocess.check_output([str(arg) for arg in args], text=True).strip("\n")


def config(flag):
    return command(["root-config", flag])


def digest():
    payload = fixture.read_bytes()
    return {"file": fixture.name, "size": len(payload), "sha256": hashlib.sha256(payload).hexdigest()}


def verify_extents(layout):
    data = fixture.read_bytes()
    positions = {}
    for line in layout:
        words = line.split()
        if words[0] == "leaf":
            continue
        if words[0] != "basket":
            branch = words[0]
            continue
        seek, size, first, end = map(int, words[1:])
        raw = data[seek:seek + size]

        def integer(at, length=4):
            return int.from_bytes(raw[at:at + length], "big")

        key = integer(14, 2)
        last = integer(key - 5)
        assert integer(last) == end - first + 1
        assert last + (end - first + 2) * 4 == size
        offsets = [integer(last + 4 + i * 4) for i in range(end - first)] + [last]
        assert offsets[0] == key and integer(size - 4) == 0
        for entry, start, stop in zip(range(first, end), offsets, offsets[1:]):
            positions[branch, entry] = seek + start
            if "." not in branch:
                assert stop - start == 4 and integer(start) == lengths[entry]
            else:
                width = 4 if branch.endswith(("fUniqueID", "fBits")) else 8
                assert stop - start == width * lengths[entry]
    return {
        "entry_6_count": positions["p4s", 6],
        "entry_6_second_status": positions["p4s.fBits", 6] + 4,
    }


def main(mode):
    if mode == "--check":
        assert json.loads(manifest.read_text())["producer_file"] == digest()
        print("Split clones producer hash verified without ROOT")
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    assert config("--version") == "6.40.04"
    with tempfile.TemporaryDirectory(prefix="froot-clones-split-") as temporary:
        producer = Path(temporary) / "producer"
        command(["c++", *shlex.split(config("--cflags")), directory / "producer.cxx",
                 "-o", producer, *shlex.split(config("--libs")), "-lPhysics"])
        if mode == "--generate":
            subprocess.run([producer, "generate", fixture.name], cwd=directory, check=True)
        layout = command([producer, "verify", fixture]).splitlines()
    result = {
        "root_version": config("--version"),
        "root_prefix": config("--prefix"),
        "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)",
        "environment": "repository flake.lock",
        "producer_file": digest(),
        "layout": layout,
        "mutations": verify_extents(layout),
    }
    if mode == "--verify":
        assert json.loads(manifest.read_text()) == result
    else:
        manifest.write_text(json.dumps(result, indent=2) + "\n")
    print("Pinned ROOT verified split clones count links, unequal baskets, and physics values")


if __name__ == "__main__":
    main(sys.argv[1])
