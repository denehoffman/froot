#!/usr/bin/env python3
"""Verify the pinned ROOT XZ fixture, its streams, and build provenance."""
import hashlib
import json
import lzma
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

DIRECTORY = Path(__file__).resolve().parent
REPOSITORY = DIRECTORY.parents[2]
FIXTURE = DIRECTORY / "events.root"
MANIFEST = DIRECTORY / "manifest.json"


def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def dependencies(*args):
    command = ["cargo", "tree", "--locked", "--prefix", "none", "--format", "{p} [{f}]",
               "--edges", "normal,build", "--no-default-features", *args]
    return subprocess.check_output(command, text=True, cwd=REPOSITORY).replace(
        f" ({REPOSITORY})", "").splitlines()


def record(data, offset, extent, decode):
    assert int.from_bytes(data[offset:offset + 4], "big") == extent
    decoded = int.from_bytes(data[offset + 6:offset + 10], "big")
    header = int.from_bytes(data[offset + 14:offset + 16], "big")
    end = offset + extent
    assert end <= len(data) and header <= extent
    result = {"offset": offset, "record_bytes": extent, "key_bytes": header,
              "decoded_bytes": decoded, "blocks": []}
    if extent - header == decoded:
        result["transport"] = "raw"
        return result
    result["transport"] = "xz"
    cursor = offset + header
    written = 0
    while cursor < end:
        assert data[cursor:cursor + 3] == b"XZ\0"
        stored, output = (int.from_bytes(data[cursor + index:cursor + index + 3], "little")
                          for index in (3, 6))
        stream = cursor + 9
        stop = stream + stored
        assert stored >= 32 and output > 0 and stop <= end
        assert data[stream:stream + 8] == b"\xfd7zXZ\0\0\x01"
        assert data[stop - 4:stop] == b"\0\x01YZ"
        footer = stop - 12
        backward_size = int.from_bytes(data[footer + 4:footer + 8], "little")
        index = footer - (backward_size + 1) * 4
        assert index > stream + 12 and data[index] == 0
        if decode:
            decoder = lzma.LZMADecompressor(format=lzma.FORMAT_XZ)
            payload = decoder.decompress(data[stream:stop], max_length=output + 1)
            assert decoder.eof and not decoder.unused_data and len(payload) == output
            assert decoder.check == lzma.CHECK_CRC32
        result["blocks"].append({
            "offset": cursor, "stream_offset": stream, "stored_bytes": stored,
            "decoded_bytes": output, "last_data_check_offset": index - 4,
            "index_offset": index, "index_crc_offset": footer - 4, "footer_offset": footer,
        })
        cursor = stop
        written += output
    assert cursor == end and written == decoded
    return result


def inspect(data, inventory, decode):
    keys = {}
    baskets = []
    for line in inventory:
        kind, *tokens = line.split()
        if kind == "streamer":
            offset, extent = map(int, tokens)
            keys["StreamerInfo"] = record(data, offset, extent, decode)
        elif kind == "key":
            name, *numbers = tokens
            offset, extent, header, decoded = map(int, numbers)
            keys[name] = record(data, offset, extent, decode)
            assert (keys[name]["key_bytes"], keys[name]["decoded_bytes"]) == (header, decoded)
        else:
            assert kind == "basket"
            index, offset, extent, first_entry = map(int, tokens)
            assert index == len(baskets)
            baskets.append({"first_entry": first_entry, **record(data, offset, extent, decode)})
    assert {name: key["transport"] for name, key in keys.items()} == {
        "events": "xz", "StreamerInfo": "xz", "description": "xz", "tiny": "raw",
    }
    assert [basket["first_entry"] for basket in baskets] == [0, 128]
    assert [len(basket["blocks"]) for basket in baskets] == [1, 2]
    assert baskets[1]["blocks"][0]["decoded_bytes"] == 0xffffff
    return {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(),
            "root_inventory": inventory, "keys": keys, "baskets": baskets}


def main(mode):
    if mode == "--check":
        expected = json.loads(MANIFEST.read_text())["fixture"]
        data = FIXTURE.read_bytes()
        assert hashlib.sha256(data).hexdigest() == expected["sha256"]
        assert inspect(data, expected["root_inventory"], False) == expected
        print("ROOT XZ fixture hash and stream inventory verified")
        return
    if mode not in ("--generate", "--verify", "--record-layout"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    version = config("--version")
    assert version == "6.40.04"
    with tempfile.TemporaryDirectory(prefix="froot-xz-") as temporary:
        executable = Path(temporary) / "producer"
        subprocess.run(["c++", *shlex.split(config("--cflags")), DIRECTORY / "producer.cxx",
                        "-o", executable, *shlex.split(config("--libs"))], check=True)
        if mode == "--generate":
            subprocess.run([executable, "generate", FIXTURE], check=True)
        inventory = subprocess.check_output([executable, "verify", FIXTURE], text=True).splitlines()
    fixture = inspect(FIXTURE.read_bytes(), inventory, True)
    result = {"root_version": version, "environment": "repository flake.lock",
              "bundled_dependency_features": dependencies("--features", "lzma"),
              "raw_dependency_features": dependencies(), "fixture": fixture}
    if mode == "--verify":
        assert result == json.loads(MANIFEST.read_text())
    else:
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    print("Pinned ROOT verified XZ events, compressed metadata, raw fallback, and complete streams")


if __name__ == "__main__":
    main(sys.argv[1])
