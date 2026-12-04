#!/usr/bin/env python3
"""Verify source and Rust TTree counted arrays with pinned ROOT and exact bytes."""
import hashlib
import json
import os
from pathlib import Path
import shlex
import struct
import subprocess
import sys
import tempfile
import zlib

DIRECTORY = Path(__file__).resolve().parent
REPO = DIRECTORY.parents[2]
FIXTURE = DIRECTORY / "events.root"
MANIFEST = DIRECTORY / "manifest.json"


def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def expected(entry):
    n = 0 if entry < 2 else entry * 3 % 8
    return {
        "n": [n],
        "ids": [entry * 100 + i for i in range(n)],
        "pairs": [value for i in range(n) for value in (entry + i * 0.5, -entry - i * 0.25)],
    }


def unpack(data, length):
    if len(data) == length:
        return data, "raw"
    blocks = bytearray()
    while data:
        assert data[:3] == b"ZL\x08"
        stored = int.from_bytes(data[3:6], "little")
        decoded = int.from_bytes(data[6:9], "little")
        body = zlib.decompress(data[9:9 + stored])
        assert len(body) == decoded
        blocks.extend(body)
        data = data[9 + stored:]
    assert len(blocks) == length
    return blocks, "zlib"


def basket(data, name, seek, size, first, stop):
    key = int.from_bytes(data[seek + 14:seek + 16], "big")
    length = int.from_bytes(data[seek + 6:seek + 10], "big")
    entry_size, rows, last = struct.unpack_from(">III", data, seek + key - 13)
    assert stop - first == rows
    body, transport = unpack(data[seek + key:seek + size], length)
    payload = bytearray()
    offsets = []
    code = "f" if name == "pairs" else "i"
    for entry in range(first, stop):
        values = expected(entry)[name]
        offsets.append(key + len(payload))
        payload.extend(struct.pack(f">{len(values)}{code}", *values))
    assert last == key + len(payload)
    assert body[:len(payload)] == payload
    if name == "n":
        assert entry_size == 4 and len(body) == len(payload)
    else:
        assert entry_size >= rows
        assert body[len(payload):] == struct.pack(f">{rows + 2}I", rows + 1, *offsets, 0)
    return {
        "seek": seek, "stored": size, "first": first, "stop": stop,
        "entry_size": entry_size, "transport": transport, "payload_sha256": digest(body),
    }


def inspect(binary, path):
    data = path.read_bytes()
    branches, classes = {}, {}
    seen = 0
    for line in subprocess.check_output([binary, "verify", path], text=True).splitlines():
        kind, name, *values = line.split()
        if kind == "leaf":
            branch_title, leaf_name, title, cls, primitive, count, width, counter = values
            branches[name] = {
                "branch_title": branch_title, "leaf_name": leaf_name, "leaf_title": title, "class": cls,
                "primitive": primitive, "static_count": int(count), "width": int(width),
                "counter": None if counter == "-" else counter, "baskets": [],
            }
        elif kind == "basket":
            branches[name]["baskets"].append(basket(data, name, *map(int, values)))
        elif kind == "class":
            classes[name] = list(map(int, values))
        else:
            assert kind == "entry" and int(name) == seen
            fields = expected(seen)
            n, *decoded = list(map(float, values))
            assert n == fields["n"][0] and decoded == fields["ids"] + fields["pairs"]
            seen += 1
    assert seen == 23
    assert list(branches) == ["n", "ids", "pairs"]
    starts = [tuple(b["first"] for b in branch["baskets"]) for branch in branches.values()]
    assert len(set(starts)) == 3
    return {"size": len(data), "sha256": digest(data), "branches": branches, "classes": classes}


def main(mode):
    if mode == "--check":
        producer = json.loads(MANIFEST.read_text())["producer"]
        assert producer["sha256"] == digest(FIXTURE.read_bytes())
        print("Counted producer hash verified without ROOT")
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    assert config("--version") == "6.40.04"
    with tempfile.TemporaryDirectory(prefix="froot-counted-") as temporary:
        build = Path(temporary)
        binary = build / "producer"
        subprocess.run(["c++", *shlex.split(config("--cflags")), DIRECTORY / "producer.cxx",
                        "-o", binary, *shlex.split(config("--libs"))], check=True)
        if mode == "--generate":
            subprocess.run([binary, "generate", FIXTURE], check=True)
        source = inspect(binary, FIXTURE)
        subprocess.run(
            ["cargo", "test", "--locked", "--offline", "--all-features", "--test", "ttree_counted",
             "writes_counter_data_and_unequal_baskets_from_borrowed_projection"],
            cwd=REPO, env={**os.environ, "FROOT_COUNTED_FIXTURE_OUTPUT": str(build)}, check=True,
        )
        outputs = {mode: inspect(binary, build / f"counted-{mode}.root") for mode in ("raw", "zlib")}
        for profile, output in outputs.items():
            assert output["classes"] == source["classes"]
            for name, branch in output["branches"].items():
                metadata = {key: value for key, value in branch.items() if key != "baskets"}
                assert metadata == {key: value for key, value in source["branches"][name].items() if key != "baskets"}
            expected_compression = profile == "zlib"
            assert any(b["transport"] == "zlib" for b in output["branches"]["pairs"]["baskets"]) == expected_compression
    result = {"root_version": config("--version"), "environment": "repository flake.lock",
              "producer": source, "writer": outputs}
    if mode == "--verify":
        assert json.loads(MANIFEST.read_text()) == result
    else:
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    print("ROOT verified shared counters, fixed inner dimensions, zero counts and unequal baskets")


if __name__ == "__main__":
    main(sys.argv[1])
