#!/usr/bin/env python3
"""Qualify primitive vector dictionaries and exact basket bodies with pinned ROOT."""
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
TYPES = ["bool", "i8", "u8", "i16", "u16", "i32", "u32", "i64", "u64", "f32", "f64"]


def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def decompress(stored, logical):
    if len(stored) == logical:
        return stored, "raw"
    decoded = bytearray()
    while stored:
        assert stored[:3] == b"ZL\x08"
        compressed = int.from_bytes(stored[3:6], "little")
        size = int.from_bytes(stored[6:9], "little")
        data = zlib.decompress(stored[9:9 + compressed])
        assert len(data) == size
        decoded.extend(data)
        stored = stored[9 + compressed:]
    assert len(decoded) == logical
    return decoded, "zlib"


def read_basket(data, layout, rows):
    seek, stored, start, stop = layout
    key = int.from_bytes(data[seek + 14:seek + 16], "big")
    logical = int.from_bytes(data[seek + 6:seek + 10], "big")
    width, count, last = struct.unpack_from(">III", data, seek + key - 13)
    assert width >= count and count == stop - start
    decoded, transport = decompress(data[seek + key:seek + stored], logical)
    payload = bytearray()
    offsets = []
    for size, values in rows[start:stop]:
        offsets.append(key + len(payload))
        frame = struct.pack(">HI", 10, size) + values
        payload.extend(struct.pack(">I", 0x40000000 | len(frame)) + frame)
    assert last == key + len(payload)
    assert decoded == payload + struct.pack(f">{count + 2}I", count + 1, *offsets, 0)
    return {
        "seek": seek, "stored": stored, "first": start, "stop": stop,
        "offset_capacity": width, "transport": transport, "body_sha256": digest(decoded),
    }


def inspect(binary, path, mode, selected="*"):
    branches, objects, classes, rows, record = {}, {}, {}, {}, None
    data = path.read_bytes()
    lines = subprocess.check_output([binary, "verify", path, mode, selected], text=True)
    for line in lines.splitlines():
        kind, name, *parts = line.split("|")
        if kind == "branch":
            cls, version, checksum, split, leaf, fixed_len, leaf_width, primitive_width = parts
            branches[name] = {
                "class": cls, "version": int(version), "checksum": int(checksum),
                "split_level": int(split), "leaf": leaf, "leaf_len": int(fixed_len),
                "leaf_width": int(leaf_width), "primitive_width": int(primitive_width), "baskets": [],
            }
            rows[name] = []
        elif kind == "row":
            entry, count, payload = parts
            assert int(entry) == len(rows[name])
            rows[name].append((int(count), bytes.fromhex(payload)))
        elif kind == "basket":
            branches[name]["baskets"].append(tuple(map(int, parts)))
        elif kind == "object":
            cls, seek, key, stored, n, payload = parts
            seek, key, stored, n = map(int, (seek, key, stored, n))
            logical = int.from_bytes(data[seek + 6:seek + 10], "big")
            body, transport = decompress(data[seek + key:seek + stored], logical)
            assert body == struct.pack(">I", n) + bytes.fromhex(payload)
            objects[name] = {
                "class": cls, "seek": seek, "key_bytes": key, "stored": stored,
                "count": n, "transport": transport, "body_sha256": digest(body),
            }
        elif kind == "metadata":
            classes[name] = list(map(int, parts))
        else:
            assert kind == "record"
            record = [name, *parts]
    for name, branch in branches.items():
        assert len(rows[name]) == 13
        assert [count for count, _ in rows[name]] == [i * 3 % 7 for i in range(13)]
        assert all(len(values) == count * branch["primitive_width"] for count, values in rows[name])
        branch["baskets"] = [read_basket(data, layout, rows[name]) for layout in branch["baskets"]]
    return {"size": len(data), "sha256": digest(data), "branches": branches,
            "objects": objects, "classes": classes, "record": record}


def main(mode):
    if mode == "--check":
        assert json.loads(MANIFEST.read_text())["producer"]["sha256"] == digest(FIXTURE.read_bytes())
        print("Primitive vector producer hash verified without ROOT")
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    assert config("--version") == "6.40.04"
    with tempfile.TemporaryDirectory(prefix="froot-vectors-") as temporary:
        build = Path(temporary)
        binary = build / "producer"
        dictionary = build / "dictionary.cxx"
        subprocess.run(["rootcling", "-f", dictionary, DIRECTORY / "VectorRecord.h",
                        DIRECTORY / "LinkDef.h"], cwd=build, check=True)
        subprocess.run(["c++", *shlex.split(config("--cflags")), DIRECTORY / "producer.cxx",
                        dictionary, "-o", binary, *shlex.split(config("--libs"))], cwd=build, check=True)
        if mode == "--generate":
            subprocess.run([binary, "generate", FIXTURE.name], cwd=DIRECTORY, check=True)
        producer = inspect(binary, FIXTURE, "all")
        assert len(producer["branches"]) == len(TYPES) * 2 and list(producer["objects"]) == TYPES
        subprocess.run(["cargo", "test", "--locked", "--offline", "--all-features", "--test", "ttree_vectors"],
                       cwd=REPO, env={**os.environ, "FROOT_VECTOR_FIXTURE_OUTPUT": str(build)}, check=True)
        skim = inspect(binary, build / "skim.root", "tree")
        assert skim["classes"] == producer["classes"]
        assert list(skim["branches"]) == TYPES
        outputs = {}
        for name in TYPES:
            tree = inspect(binary, build / f"{name}-tree.root", "tree", name)
            branch = tree["branches"][name]
            for field in ("class", "version", "checksum", "leaf", "leaf_len", "leaf_width", "primitive_width"):
                assert branch[field] == producer["branches"][name][field]
            assert tree["classes"] == producer["classes"]
            assert [b["first"] for b in branch["baskets"]] == [0, 4, 8, 12]
            obj = inspect(binary, build / f"{name}-object.root", "object", name)
            assert obj["objects"][name]["body_sha256"] == producer["objects"][name]["body_sha256"]
            outputs[name] = {"tree": tree, "object": obj}
        record = inspect(binary, build / "record.root", "record")
        assert record["record"] == producer["record"]
    result = {"root_version": config("--version"), "environment": "repository flake.lock",
              "producer": producer, "writer": outputs, "record_writer": record}
    if mode == "--verify":
        assert json.loads(MANIFEST.read_text()) == result
    else:
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    print("Pinned ROOT verified eleven primitive vector families, their dictionaries and an embedded vector")


if __name__ == "__main__":
    main(sys.argv[1])
