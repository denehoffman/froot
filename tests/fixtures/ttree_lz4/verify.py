#!/usr/bin/env python3
"""Verify the native LZ4 fixture and its physical block inventory."""
import ctypes
import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

DIRECTORY = Path(__file__).resolve().parent
FIXTURE = DIRECTORY / "events.root"
MANIFEST = DIRECTORY / "manifest.json"
REPOSITORY = DIRECTORY.parents[2]


def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def integer(data):
    return int.from_bytes(data, "big")


def dependency_features(*args):
    command = ["cargo", "tree", "--locked", "--prefix", "none", "--format", "{p} [{f}]",
               "--edges", "normal", "--no-default-features", *args]
    return subprocess.check_output(command, text=True, cwd=REPOSITORY).replace(
        f" ({REPOSITORY})", "").splitlines()


def block_lengths(data, offset):
    return (int.from_bytes(data[offset + index:offset + index + 3], "little")
            for index in (3, 6))


def record(data, offset, extent, xxh64=None):
    assert integer(data[offset:offset + 4]) == extent
    decoded = integer(data[offset + 6:offset + 10])
    header = integer(data[offset + 14:offset + 16])
    end = offset + extent
    assert end <= len(data) and header <= extent
    result = {"offset": offset, "record_bytes": extent, "key_bytes": header,
              "decoded_bytes": decoded, "blocks": []}
    if extent - header == decoded:
        result["transport"] = "raw"
        return result
    result["transport"] = "lz4"
    cursor = offset + header
    written = 0
    while cursor < end:
        assert data[cursor:cursor + 3] == b"L4\x01"
        stored, output = block_lengths(data, cursor)
        checksum = cursor + 9
        compressed = checksum + 8
        stop = checksum + stored
        assert stored > 8 and output > 0 and stop <= end
        canonical = data[checksum:compressed]
        if xxh64 is not None:
            assert xxh64(data[compressed:stop], stored - 8, 0).to_bytes(8, "big") == canonical
        result["blocks"].append({
            "offset": cursor, "stored_body_bytes": stored, "decoded_bytes": output,
            "xxh64_offset": checksum, "xxh64_be": canonical.hex(), "compressed_offset": compressed,
        })
        written += output
        cursor = stop
    assert cursor == end and written == decoded
    return result


def inspect(data, lines, xxh64):
    keys = {}
    baskets = []
    for line in lines:
        kind, *tokens = line.split()
        if kind == "streamer":
            offset, extent = map(int, tokens)
            keys["StreamerInfo"] = record(data, offset, extent, xxh64)
        elif kind == "key":
            name, *numbers = tokens
            offset, extent, header, decoded = map(int, numbers)
            keys[name] = record(data, offset, extent, xxh64)
            assert (keys[name]["key_bytes"], keys[name]["decoded_bytes"]) == (header, decoded)
        else:
            assert kind == "basket"
            index, offset, extent, first_entry = map(int, tokens)
            assert index == len(baskets)
            baskets.append({"first_entry": first_entry, **record(data, offset, extent, xxh64)})
    assert {name: key["transport"] for name, key in keys.items()} == {
        "events": "lz4", "StreamerInfo": "lz4", "description": "lz4", "tiny": "raw",
    }
    assert [basket["first_entry"] for basket in baskets] == [0, 128]
    assert [len(basket["blocks"]) for basket in baskets] == [1, 2]
    assert baskets[1]["blocks"][0]["decoded_bytes"] == 0xffffff
    assert baskets[1]["blocks"][0]["decoded_bytes"] % 4 != 0
    return keys, baskets


def main(mode):
    if mode == "--check":
        data = FIXTURE.read_bytes()
        expected = json.loads(MANIFEST.read_text())
        assert len(data) == expected["size_bytes"]
        assert hashlib.sha256(data).hexdigest() == expected["sha256"]
        keys, baskets = inspect(data, expected["root_inventory"], None)
        assert keys == expected["keys"] and baskets == expected["baskets"]
        print("ROOT LZ4 fixture hash and block inventory verified")
        return
    if mode not in ("--generate", "--verify", "--record-layout"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    version = config("--version")
    assert version == "6.40.04"
    core = ctypes.CDLL(Path(config("--libdir")) / "libCore.so")
    xxh64 = core.XXH64
    xxh64.argtypes = (ctypes.c_char_p, ctypes.c_size_t, ctypes.c_uint64)
    xxh64.restype = ctypes.c_uint64
    assert xxh64(b"", 0, 0) == 0xef46db3751d8e999
    with tempfile.TemporaryDirectory(prefix="froot-lz4-") as temporary:
        executable = Path(temporary) / "producer"
        subprocess.run(["c++", *shlex.split(config("--cflags")), DIRECTORY / "producer.cxx",
                        "-o", executable, *shlex.split(config("--libs"))], check=True)
        if mode == "--generate":
            subprocess.run([executable, "generate", FIXTURE], check=True)
        lines = subprocess.check_output([executable, "verify", FIXTURE], text=True).splitlines()
    data = FIXTURE.read_bytes()
    keys, baskets = inspect(data, lines, xxh64)
    result = {"root_version": version, "environment": "repository flake.lock",
              "lz4_dependency_features": dependency_features("--features", "lz4"),
              "raw_dependency_features": dependency_features(),
              "size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(),
              "root_inventory": lines, "keys": keys, "baskets": baskets}
    if mode in ("--generate", "--record-layout"):
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    else:
        assert result == json.loads(MANIFEST.read_text())
    print("Pinned ROOT verified all events, metadata, raw fallback, and canonical LZ4 checksums")


if __name__ == "__main__":
    main(sys.argv[1])
