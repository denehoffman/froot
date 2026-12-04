#!/usr/bin/env python3
"""Cross-check TTree-owned UserInfo readback and wire references with pinned ROOT."""
import hashlib
import json
from pathlib import Path
import shlex
import struct
import subprocess
import sys
import tempfile
import zlib

DIRECTORY = Path(__file__).resolve().parent
FILES = {"raw": DIRECTORY / "events.root", "zlib": DIRECTORY / "events-zlib.root"}
MANIFEST = DIRECTORY / "manifest.json"
STATUS_MASK = 0x00FFFFFF


def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def payload(data, logical):
    if len(data) == logical:
        return data, "raw"
    out = bytearray()
    while data:
        assert data[:3] == b"ZL\x08"
        compressed = int.from_bytes(data[3:6], "little")
        decoded = int.from_bytes(data[6:9], "little")
        block = zlib.decompress(data[9:9 + compressed])
        assert len(block) == decoded
        out.extend(block)
        data = data[9 + compressed:]
    assert len(out) == logical
    return bytes(out), "zlib"


def word(data, at):
    return struct.unpack_from(">I", data, at)[0]


def frame(data, at):
    size, version = struct.unpack_from(">IH", data, at)
    assert size >> 30 == 1
    end = at + 4 + (size & 0x3FFFFFFF)
    assert at + 6 <= end <= len(data)
    return version, at + 6, end


def string(data, at):
    size = data[at]
    at += 1
    if size == 255:
        size = word(data, at)
        at += 4
    assert at + size <= len(data)
    return data[at:at + size], at + size


def pointer(data, at, base, classes):
    count = word(data, at)
    assert count != 0
    if count >> 30 == 0:
        return None, count - base, at + 4
    assert count >> 30 == 1
    end = at + 4 + (count & 0x3FFFFFFF)
    tag = word(data, at + 4)
    if tag == 0xFFFFFFFF:
        stop = data.index(0, at + 8, end)
        name = data[at + 8:stop].decode("ascii")
        classes[at + 4 + base] = name
        return name, stop + 1, end
    assert tag >> 31 == 1
    return classes[tag & 0x7FFFFFFF], at + 8, end


def object_body(data, start, end, link):
    name = link["class"]
    if name != "TObject":
        version, start, stop = frame(data, start)
        assert stop == end and version == link["version"]
    base, uid, bits = struct.unpack_from(">HII", data, start)
    assert base == 1 and uid == link["unique_id"] and bits & STATUS_MASK == link["status_bits"]
    at = start + 10
    values = []
    while at < end:
        value, at = string(data, at)
        values.append(value.hex())
    assert at == end and values == link["byte_fields"]


def inspect_list(data, key_header, metadata, links, interior):
    assert data[-4:] == bytes(4)  # Empty fBranchRef.
    if metadata is None:
        assert data[-28:] == bytes(28)
        return None
    base = key_header + 2
    classes = {}
    location = data.index(b"\xff\xff\xff\xffTList\0") - 4
    name, start, end = pointer(data, location, base, classes)
    assert name == "TList" and end == len(data) - 4
    version, at, stop = frame(data, start)
    assert version == metadata["version"] and stop == end
    base_version, uid, bits, = struct.unpack_from(">HII", data, at)
    assert base_version == 1 and uid == metadata["unique_id"] and bits & STATUS_MASK == metadata["status_bits"]
    value, at = string(data, at + 10)
    assert value.hex() == metadata["name_hex"]
    count = word(data, at)
    assert count == metadata["links"]
    at += 4
    if interior:
        first, first_body, first_end = pointer(data, at, base, classes)
        assert first == interior[0]
        option, at = string(data, first_end)
        assert option == b"container"
        name, target, at = pointer(data, at, base, classes)
        assert name is None and first_body <= target < first_end
        option, at = string(data, at)
        assert option == b"interior" and at == end
        return {"list_at": location, "interior_target": target, "body_sha256": digest(data[start:end])}
    definitions = {}
    for expected in links:
        position = at
        name, object_start, at = pointer(data, at, base, classes)
        if name is None:
            assert definitions[object_start] == expected["target"]
            expected["reference"] = object_start
        else:
            assert name == expected["class"]
            definitions[position] = expected["target"]
            expected["definition"] = position
            object_body(data, object_start, at, expected)
        option, at = string(data, at)
        assert option.hex() == expected["option_hex"]
    assert at == end and len(definitions) == (4 if count else 0)
    return {"list_at": location, "body_sha256": digest(data[start:end])}


def inspect(exe, path):
    content = path.read_bytes()
    trees = {}
    lines = subprocess.check_output([exe, "verify", path], text=True).splitlines()
    for line in lines:
        kind, name, *parts = line.split("|")
        if kind == "tree":
            seek, key, stored, logical, present = map(int, parts)
            body, transport = payload(content[seek + key:seek + stored], logical)
            assert word(body, 0) == 0x40000000 | (len(body) - 4)
            trees[name] = {
                "seek": seek, "key_bytes": key, "stored": stored, "transport": transport,
                "present": bool(present), "metadata": None, "links": [], "body": body,
            }
        elif kind == "list":
            version, uid, bits, count = map(int, parts[:4])
            trees[name]["metadata"] = {
                "version": version, "unique_id": uid, "status_bits": bits,
                "links": count, "name_hex": parts[4],
            }
        elif kind == "interior":
            trees[name]["interior"] = parts
        else:
            assert kind == "link"
            position, target, cls, version, checksum, uid, bits, option, *fields = parts
            trees[name]["links"].append({
                "position": int(position), "target": int(target), "class": cls,
                "version": int(version), "checksum": int(checksum), "unique_id": int(uid),
                "status_bits": int(bits), "option_hex": option, "byte_fields": fields,
            })
    for tree in trees.values():
        assert tree["present"] == (tree["metadata"] is not None)
        tree["wire"] = inspect_list(tree.pop("body"), tree["key_bytes"], tree["metadata"],
                                    tree["links"], tree.get("interior"))
    return {"size": len(content), "sha256": digest(content), "trees": trees}


def main(mode):
    if mode == "--check":
        stored = json.loads(MANIFEST.read_text())["files"]
        for profile, path in FILES.items():
            assert stored[profile]["sha256"] == digest(path.read_bytes())
        print("UserInfo producer hashes verified without ROOT")
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    assert config("--version") == "6.40.04"
    with tempfile.TemporaryDirectory(prefix="froot-userinfo-") as temporary:
        exe = Path(temporary) / "producer"
        subprocess.run(["c++", *shlex.split(config("--cflags")), DIRECTORY / "producer.cxx",
                        "-o", exe, *shlex.split(config("--libs"))], check=True)
        if mode == "--generate":
            for profile, path in FILES.items():
                subprocess.run([exe, "generate", path, profile], check=True)
        sources = {profile: inspect(exe, path) for profile, path in FILES.items()}
    assert sources["raw"]["trees"]["events"]["transport"] == "raw"
    assert sources["zlib"]["trees"]["events"]["transport"] == "zlib"
    for name in sources["raw"]["trees"]:
        a = sources["raw"]["trees"][name]
        b = sources["zlib"]["trees"][name]
        assert a["metadata"] == b["metadata"] and a["links"] == b["links"] and a["wire"] == b["wire"]
    result = {"root_version": config("--version"), "environment": "repository flake.lock",
              "files": sources}
    if mode == "--verify":
        assert json.loads(MANIFEST.read_text()) == result
    else:
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    print("Pinned ROOT verified optional UserInfo, ordered links, distinct objects, and aliases")


if __name__ == "__main__":
    main(sys.argv[1])
