#!/usr/bin/env python3
"""Reopen froot leaf lists in ROOT and compare exact row-major basket bytes."""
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
LAYOUTS = {
    "matrix": (">6i", 24),
    "single": (">?", 1),
    "packet": (">dI4H", 20),
}


def root_config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def fingerprint(path):
    data = path.read_bytes()
    return {"size": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def expected_rows(name):
    for row in range(39):
        if name == "matrix":
            yield [row * 100 + i * 10 + j for i in range(2) for j in range(3)]
        elif name == "single":
            yield [bool(row % 2)]
        else:
            yield [row * 0.25 - 3, 4_000_000_000 + row, *range(50_000 + 4 * row, 50_004 + 4 * row)]


def decode(raw, length):
    if len(raw) == length:
        return raw, "raw"
    decoded = bytearray()
    while raw:
        assert raw[:3] == b"ZL\x08"
        stored = int.from_bytes(raw[3:6], "little")
        block_size = int.from_bytes(raw[6:9], "little")
        block = zlib.decompress(raw[9:9 + stored])
        assert len(block) == block_size
        decoded.extend(block)
        raw = raw[9 + stored:]
    assert len(decoded) == length
    return decoded, "zlib"


def inspect(binary, path, selected=None):
    args = [binary, "verify", path]
    if selected:
        args.append(selected)
    data = path.read_bytes()
    branches, classes = {}, {}
    for line in subprocess.check_output(args, text=True).splitlines():
        kind, name, *values = line.split()
        if kind == "branch":
            branches[name] = {"title": values[0], "leaves": [], "baskets": [], "values": []}
        elif kind == "class":
            classes[name] = [int(value) for value in values]
        elif kind == "leaf":
            leaf, title, cls, primitive, count, width, offset, unsigned = values
            branches[name]["leaves"].append({
                "name": leaf, "title": title, "class": cls, "type": primitive,
                "count": int(count), "width": int(width), "offset": int(offset), "unsigned": bool(int(unsigned)),
            })
        elif kind == "row":
            assert int(values[0]) == len(branches[name]["values"])
            branches[name]["values"].append([float(value) for value in values[1:]])
        else:
            assert kind == "basket"
            seek, size, start, stop = (int(value) for value in values)
            key = int.from_bytes(data[seek + 14:seek + 16], "big")
            length = int.from_bytes(data[seek + 6:seek + 10], "big")
            width, rows, last = struct.unpack_from(">III", data, seek + key - 13)
            layout, expected_width = LAYOUTS[name]
            assert width == expected_width
            assert rows == stop - start and last == key + length and length == width * rows
            body, transport = decode(data[seek + key:seek + size], length)
            expected = b"".join(struct.pack(layout, *row) for row in list(expected_rows(name))[start:stop])
            assert body == expected
            branches[name]["baskets"].append({
                "seek": seek, "stored": size, "first": start, "stop": stop,
                "entry_bytes": width, "transport": transport,
                "payload_sha256": hashlib.sha256(body).hexdigest(),
            })
    for name, branch in branches.items():
        assert branch.pop("values") == list(expected_rows(name))
    return {"file": fingerprint(path), "branches": branches, "classes": classes}


def main(mode):
    if mode == "--check":
        assert json.loads(MANIFEST.read_text())["producer"]["file"] == fingerprint(FIXTURE)
        print("Fixed leaf-list producer hash verified without ROOT")
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    assert root_config("--version") == "6.40.04"
    with tempfile.TemporaryDirectory(prefix="froot-ttree-fixed-") as temporary:
        build = Path(temporary)
        binary = build / "producer"
        subprocess.run(["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "producer.cxx",
                        "-o", binary, *shlex.split(root_config("--libs"))], check=True)
        if mode == "--generate":
            subprocess.run([binary, "generate", FIXTURE], check=True)
        producer = inspect(binary, FIXTURE)
        assert list(producer["branches"]) == list(LAYOUTS)
        subprocess.run(
            ["cargo", "test", "--locked", "--offline", "--all-features", "--test", "ttree_fixed",
             "fixed_writer_round_trips_root_arrays_and_leaf_lists"],
            cwd=REPO, env={**os.environ, "FROOT_FIXED_FIXTURE_OUTPUT": str(build)}, check=True,
        )
        outputs = {}
        for profile in ("raw", "zlib"):
            for name, reference in producer["branches"].items():
                key = f"{name}-{profile}"
                output = inspect(binary, build / (key + ".root"), name)
                branch = output["branches"][name]
                for field in ("title", "leaves"):
                    assert branch[field] == reference[field]
                assert [item["first"] for item in branch["baskets"]] == [0, 8, 16, 24, 32]
                assert (any(item["transport"] == "zlib" for item in branch["baskets"])
                        == (profile == "zlib" and name != "single"))
                assert output["classes"] == {
                    leaf["class"]: producer["classes"][leaf["class"]] for leaf in branch["leaves"]
                }
                outputs[key] = output
    result = {
        "root_version": root_config("--version"),
        "environment": "repository flake.lock",
        "producer": producer,
        "writer": outputs,
    }
    if mode == "--verify":
        assert json.loads(MANIFEST.read_text()) == result
    else:
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    print("Pinned ROOT verified fixed arrays and mixed leaf lists in raw and zlib writer outputs")


if __name__ == "__main__":
    main(sys.argv[1])
