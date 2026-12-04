#!/usr/bin/env python3
"""Verify native ROOT Zstandard fixtures, frames, and dependency provenance."""
import ctypes
import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

DIRECTORY = Path(__file__).resolve().parent
REPOSITORY = DIRECTORY.parents[2]
MANIFEST = DIRECTORY / "manifest.json"
FIXTURES = {"ordinary": DIRECTORY / "events.root",
            "checksummed": DIRECTORY / "events-checksummed.root"}


def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def integer(data):
    return int.from_bytes(data, "big")


def native_functions():
    core = ctypes.CDLL(Path(config("--libdir")) / "libCore.so")
    version = core.ZSTD_versionNumber
    version.argtypes = []
    version.restype = ctypes.c_uint
    frame_size = core.ZSTD_findFrameCompressedSize
    frame_size.argtypes = (ctypes.c_char_p, ctypes.c_size_t)
    frame_size.restype = ctypes.c_size_t
    content_size = core.ZSTD_getFrameContentSize
    content_size.argtypes = (ctypes.c_char_p, ctypes.c_size_t)
    content_size.restype = ctypes.c_uint64
    return version(), (frame_size, content_size)


def dependency_features(*args):
    command = ["cargo", "tree", "--locked", "--prefix", "none", "--format", "{p} [{f}]",
               "--edges", "normal,build", "--no-default-features", *args]
    return subprocess.check_output(command, text=True, cwd=REPOSITORY).replace(
        f" ({REPOSITORY})", "").splitlines()


def record(data, offset, extent, native=None):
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
    result["transport"] = "zstd"
    cursor = offset + header
    written = 0
    while cursor < end:
        assert data[cursor:cursor + 3] == b"ZS\x01"
        stored, output = (int.from_bytes(data[cursor + idx:cursor + idx + 3], "little")
                          for idx in (3, 6))
        frame_offset = cursor + 9
        stop = frame_offset + stored
        assert stored >= 9 and output > 0 and stop <= end
        frame = data[frame_offset:stop]
        assert frame[:4] == b"\x28\xb5\x2f\xfd"
        checksum = bool(frame[4] & 4)
        if native is not None:
            frame_size, content_size = native
            assert frame_size(frame, stored) == stored
            assert content_size(frame, stored) == output
        result["blocks"].append({
            "offset": cursor, "frame_offset": frame_offset, "stored_bytes": stored,
            "decoded_bytes": output, "checksum": checksum,
            "checksum_offset": stop - 4 if checksum else None,
            "checksum_le": frame[-4:].hex() if checksum else None,
        })
        cursor = stop
        written += output
    assert cursor == end and written == decoded
    return result


def inspect(data, inventory, checksummed, native=None):
    keys = {}
    baskets = []
    for line in inventory:
        kind, *tokens = line.split()
        if kind == "streamer":
            offset, extent = map(int, tokens)
            keys["StreamerInfo"] = record(data, offset, extent, native)
        elif kind == "key":
            name, *numbers = tokens
            offset, extent, header, decoded = map(int, numbers)
            keys[name] = record(data, offset, extent, native)
            assert (keys[name]["key_bytes"], keys[name]["decoded_bytes"]) == (header, decoded)
        else:
            assert kind == "basket"
            index, offset, extent, first_entry = map(int, tokens)
            assert index == len(baskets)
            baskets.append({"first_entry": first_entry, **record(data, offset, extent, native)})
    assert {name: key["transport"] for name, key in keys.items()} == {
        "events": "zstd", "StreamerInfo": "zstd", "description": "zstd", "tiny": "raw",
    }
    assert [basket["first_entry"] for basket in baskets] == [0, 128]
    assert [len(basket["blocks"]) for basket in baskets] == [1, 2]
    assert baskets[1]["blocks"][0]["decoded_bytes"] == 0xffffff
    for item in [*keys.values(), *baskets]:
        assert all(block["checksum"] == checksummed for block in item["blocks"])
    return {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(),
            "root_inventory": inventory, "keys": keys, "baskets": baskets}


def main(mode):
    if mode == "--check":
        result = json.loads(MANIFEST.read_text())
        for profile, fixture in FIXTURES.items():
            expected = result["files"][profile]
            assert inspect(fixture.read_bytes(), expected["root_inventory"],
                           profile == "checksummed") == expected
        print("ROOT Zstandard fixture hashes and frame inventory verified")
        return
    if mode not in ("--generate", "--verify", "--record-layout"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    version = config("--version")
    assert version == "6.40.04"
    native_version, native = native_functions()
    with tempfile.TemporaryDirectory(prefix="froot-zstd-") as temporary:
        executable = Path(temporary) / "producer"
        subprocess.run(["c++", *shlex.split(config("--cflags")), DIRECTORY / "producer.cxx",
                        "-o", executable, *shlex.split(config("--libs")), "-ldl",
                        "-Wl,--export-dynamic-symbol=ZSTD_compressCCtx"], check=True)
        if mode == "--generate":
            subprocess.run([executable, "generate", FIXTURES["ordinary"]], check=True)
            subprocess.run([executable, "generate-checksummed", FIXTURES["checksummed"]], check=True)
        files = {}
        for profile, fixture in FIXTURES.items():
            inventory = subprocess.check_output([executable, "verify", fixture], text=True).splitlines()
            files[profile] = inspect(fixture.read_bytes(), inventory, profile == "checksummed", native)
    result = {"root_version": version, "environment": "repository flake.lock",
              "root_native_zstd_version": native_version,
              "bundled_dependency_features": dependency_features("--features", "zstd"),
              "raw_dependency_features": dependency_features(), "files": files}
    if mode == "--verify":
        assert result == json.loads(MANIFEST.read_text())
    else:
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    print("Pinned ROOT verified Zstandard events, metadata, raw fallback, and checksummed frames")


if __name__ == "__main__":
    main(sys.argv[1])
