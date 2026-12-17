#!/usr/bin/env python3
"""Check the mixed-transport fixture, optionally re-producing it with ROOT."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess
import tempfile

DIRECTORY = Path(__file__).resolve().parent
FIXTURE = DIRECTORY / "payloads.root"
MANIFEST = DIRECTORY / "manifest.json"
ROOT_VERSION = "6.40.04"
MAGIC = {"zlib": b"ZL\x08", "lz4": b"L4\x01", "zstd": b"ZS\x01", "lzma": b"XZ\x00"}


def inventory(data, root_records):
    def record(offset, size, magic=None):
        assert 0 < offset < offset + size <= len(data)
        assert int.from_bytes(data[offset:offset + 4], "big") == size
        decoded = int.from_bytes(data[offset + 6:offset + 10], "big")
        key = int.from_bytes(data[offset + 14:offset + 16], "big")
        assert 0 < key < size
        stored = size - key
        if magic is None:
            assert stored == decoded
        else:
            start = offset + key
            assert data[start:start + 3] == magic
            assert int.from_bytes(data[start + 3:start + 6], "little") == stored - 9
            assert int.from_bytes(data[start + 6:start + 9], "little") == decoded
            assert stored < decoded
        return {"offset": offset, "record_bytes": size, "decoded_bytes": decoded}

    records = {}
    for line in root_records:
        name, *coordinates = line.split()
        assert name not in records
        numbers = list(map(int, coordinates))
        metadata = record(*numbers[:2])
        records[name] = {"metadata": metadata}
        if name != "StreamerInfo":
            records[name]["basket"] = record(*numbers[2:], MAGIC[name])
    assert set(records) == {"StreamerInfo", *MAGIC}
    return {"root_version": ROOT_VERSION, "size_bytes": len(data),
            "sha256": hashlib.sha256(data).hexdigest(), "root_records": root_records,
            "records": records}


def root_config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def reproduce(mode):
    assert root_config("--version") == ROOT_VERSION
    with tempfile.TemporaryDirectory() as directory:
        executable = Path(directory) / "producer"
        subprocess.run(["c++", *shlex.split(root_config("--cflags")),
                        DIRECTORY / "producer.cxx", *shlex.split(root_config("--libs")),
                        "-o", executable], check=True)
        produced = Path(directory) / "payloads.root"
        # ROOT encodes its fixed reproducible timestamp in local time. The fixture used UTC-6.
        subprocess.run([executable, "write", produced], check=True, env={**os.environ, "TZ": "CST6"})
        data = produced.read_bytes()
        source = produced if mode == "--record" else FIXTURE
        lines = subprocess.check_output([executable, "read", source], text=True).splitlines()
        result = inventory(data, lines)
        if mode == "--record":
            FIXTURE.write_bytes(data)
            MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
        else:
            assert data == FIXTURE.read_bytes()
            assert result == json.loads(MANIFEST.read_text())


def verify_writers():
    with tempfile.TemporaryDirectory(prefix="froot-codec-writers-") as directory:
        root = DIRECTORY.parents[2]
        subprocess.run(["cargo", "test", "--locked", "--test", "write_compression"],
                       cwd=root, env={**os.environ, "FROOT_CODEC_OUTPUT": directory}, check=True)
        macro = (DIRECTORY / "verify_writers.C").relative_to(root)
        subprocess.run(["root", "-l", "-b", "-q", f"{macro}({json.dumps(directory)})"],
                       cwd=root, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--check", dest="mode", action="store_const", const="--check")
    modes.add_argument("--verify", dest="mode", action="store_const", const="--verify")
    modes.add_argument("--record", dest="mode", action="store_const", const="--record")
    mode = parser.parse_args().mode or "--check"
    if not __debug__:
        parser.error("fixture verification requires Python assertions")
    if mode == "--check":
        expected = json.loads(MANIFEST.read_text())
        assert inventory(FIXTURE.read_bytes(), expected["root_records"]) == expected
    else:
        reproduce(mode)
        if mode == "--verify":
            verify_writers()
    print(f"Codec profile fixture {mode[2:]} passed")


if __name__ == "__main__":
    main()
