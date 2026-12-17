#!/usr/bin/env python3
"""Verify exact string values and framing against the pinned ROOT producer."""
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


def value_body(value):
    length = len(value)
    prefix = struct.pack(">BI", 255, length) if length >= 255 else bytes([length])
    return prefix + value


def decompress(encoded, logical):
    if len(encoded) == logical:
        return encoded, "raw"
    parts = bytearray()
    while encoded:
        assert encoded[:3] == b"ZL\x08"
        stored = int.from_bytes(encoded[3:6], "little")
        decoded = int.from_bytes(encoded[6:9], "little")
        value = zlib.decompress(encoded[9:9 + stored])
        assert len(value) == decoded
        parts.extend(value)
        encoded = encoded[9 + stored:]
    assert len(parts) == logical
    return parts, "zlib"


def key_body(data, seek, key, stored):
    logical = int.from_bytes(data[seek + 6:seek + 10], "big")
    return decompress(data[seek + key:seek + stored], logical)


def basket_body(data, layout, rows, character_leaf):
    seek, stored, first, stop = layout
    key = int.from_bytes(data[seek + 14:seek + 16], "big")
    capacity, count, last = struct.unpack_from(">III", data, seek + key - 13)
    assert stop - first == count <= capacity
    actual, transport = key_body(data, seek, key, stored)
    offsets = []
    expected = bytearray()
    for value in rows[first:stop]:
        offsets.append(key + len(expected))
        if value or not character_leaf:
            expected.extend(value_body(value))
    assert last == key + len(expected)
    expected.extend(struct.pack(f">{count + 2}I", count + 1, *offsets, 0))
    assert actual == expected
    return {
        "seek": seek, "stored": stored, "first": first, "stop": stop,
        "offset_capacity": capacity, "transport": transport, "body_sha256": digest(actual),
    }


def inspect(executable, path):
    data = path.read_bytes()
    branches, keys, classes, values = {}, {}, {}, {}
    for line in subprocess.check_output([executable, "verify", path], text=True).splitlines():
        kind, name, *parts = line.split("|")
        if kind == "branch":
            branch, title, split, leaf, length, width, maximum = parts
            branches[name] = {
                "branch_class": branch, "title": title, "split": int(split), "leaf_class": leaf,
                "leaf_length": int(length), "leaf_width": int(width), "maximum": int(maximum),
                "baskets": [],
            }
            values[name] = []
        elif kind == "element":
            classes_name, version, checksum = parts
            branches[name]["source_class"] = [classes_name, int(version), int(checksum)]
        elif kind == "entry":
            assert int(parts[0]) == len(values[name])
            values[name].append(bytes.fromhex(parts[1]))
        elif kind == "basket":
            branches[name]["baskets"].append(tuple(map(int, parts)))
        elif kind == "key":
            class_name, seek, key, stored, value = parts
            seek, key, stored = map(int, (seek, key, stored))
            body, transport = key_body(data, seek, key, stored)
            assert body == value_body(bytes.fromhex(value))
            keys[name] = {
                "class": class_name, "seek": seek, "key_bytes": key, "stored": stored,
                "body_sha256": digest(body), "transport": transport,
            }
        else:
            assert kind == "info"
            classes[name] = list(map(int, parts))
    for name, branch in branches.items():
        assert [len(value) for value in values[name]] == [0, 5, 4, 1 if name == "leaf" else 4, 254, 255, 256, 300]
        branch["baskets"] = [basket_body(data, layout, values[name], name == "leaf") for layout in branch["baskets"]]
    return {"size": len(data), "sha256": digest(data), "branches": branches, "keys": keys, "classes": classes}


def main(mode):
    if mode == "--check":
        assert json.loads(MANIFEST.read_text())["producer"]["sha256"] == digest(FIXTURE.read_bytes())
        print("String producer hash verified without ROOT")
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    assert config("--version") == "6.40.04"
    with tempfile.TemporaryDirectory(prefix="froot-strings-") as temporary:
        build = Path(temporary)
        executable = build / "producer"
        subprocess.run(["c++", *shlex.split(config("--cflags")), DIRECTORY / "producer.cxx",
                        "-o", executable, *shlex.split(config("--libs"))], check=True)
        if mode == "--generate":
            subprocess.run([executable, "generate", FIXTURE.name], cwd=DIRECTORY, check=True)
        producer = inspect(executable, FIXTURE)
        assert list(producer["branches"]) == ["std", "root", "leaf"]
        assert list(producer["keys"]) == ["stdValue", "rootValue"]
        subprocess.run(["cargo", "test", "--locked", "--offline", "--all-features", "--test", "ttree_strings",
                        "writes_class_and_leaf_strings_that_reopen_as_the_exact_bytes"],
                       cwd=REPO, env={**os.environ, "FROOT_STRING_FIXTURE_OUTPUT": str(build)}, check=True)
        outputs = {}
        for name in ("std", "root", "leaf"):
            output = inspect(executable, build / f"{name}-tree.root")
            branch = output["branches"][name]
            expected = producer["branches"][name]
            assert {k: v for k, v in branch.items() if k != "baskets"} == {
                k: v for k, v in expected.items() if k != "baskets"
            }
            assert [b["first"] for b in branch["baskets"]] == [0, 3, 6]
            assert all(fields == producer["classes"][cls] for cls, fields in output["classes"].items())
            outputs[f"{name}-tree"] = output
        for name in ("std", "root"):
            output = inspect(executable, build / f"{name}-object.root")
            key = name + "Value"
            assert output["keys"][key]["class"] == producer["keys"][key]["class"]
            assert output["keys"][key]["body_sha256"] == producer["keys"][key]["body_sha256"]
            outputs[f"{name}-object"] = output
    result = {"root_version": config("--version"), "environment": "repository flake.lock",
              "producer": producer, "writer": outputs}
    if mode == "--verify":
        assert json.loads(MANIFEST.read_text()) == result
    else:
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    print("ROOT independently verified std::string, TString and /C values and basket framing")


if __name__ == "__main__":
    main(sys.argv[1])
