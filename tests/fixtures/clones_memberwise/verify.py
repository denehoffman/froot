#!/usr/bin/env python3
"""Verify pinned ROOT readback and actual TClonesArray bypass action groups."""
import hashlib
import json
from pathlib import Path
import shlex
import struct
import subprocess
import sys
import tempfile

directory = Path(__file__).resolve().parent
fixture = directory / "events.root"
manifest = directory / "manifest.json"
lengths = [0, 3, 1, 5, 0, 2, 4, 1, 0]


def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def fingerprint():
    data = fixture.read_bytes()
    return {"file": fixture.name, "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def inspect(data, inventory):
    def integer(at, width, signed=False):
        return int.from_bytes(data[at:at + width], "big", signed=signed)

    def text(at):
        size = data[at]
        assert size < 255
        return data[at + 1:at + 1 + size], at + 1 + size

    def frame(at, length, name, event, count):
        four = name == "p4s"
        assert integer(at, 4) == 0x40000000 | (length - 4)
        assert integer(at + 4, 2) == 4
        assert struct.unpack_from(">HII", data, at + 6) == (1, 50 + event, 0x1100)
        instance, end = text(at + 16)
        assert instance == (b"dense-\xff-name" if event % 2 else b"empty-dense")
        contained, count_at = text(end)
        assert contained == (b"TLorentzVector;4" if four else b"TVector3;3")
        assert struct.unpack_from(">ii", data, count_at) == (count, -3)
        start = count_at + 8
        assert at + length - start == count * (58 if four else 34)
        for slot in range(count):
            assert struct.unpack_from(">HII", data, start + 10 * slot) == (1, event * 1000 + slot, 0)
            x = event * 100 + slot + 0.25
            if four:
                nested = start + 10 * count + 40 * slot
                assert struct.unpack_from(">IHHII", data, nested) == (0x40000024, 3, 1, 0, 0)
                assert struct.unpack_from(">ddd", data, nested + 16) == (x, -x, x + 0.5)
                assert struct.unpack_from(">d", data, start + 50 * count + 8 * slot) == (x + 10,)
            else:
                for group, expected in enumerate((x, -x, x + 0.5)):
                    assert struct.unpack_from(">d", data, start + 10 * count + 8 * (group * count + slot)) == (expected,)
        return {"frame": at, "selector": end + 1, "count": count_at, "actions": start}

    entries = {}
    keys = {}
    for line in inventory:
        kind, name, *parts = line.split()
        values = list(map(int, parts))
        if kind == "key":
            offset, key_bytes, length = values
            keys[name] = frame(offset + key_bytes, length, name, 1, 4)
        if kind == "basket":
            offset, size, first, last = values
            key_bytes = integer(offset + 14, 2)
            end = integer(offset + key_bytes - 5, 4)
            table = offset + end
            assert integer(table, 4) == last - first + 1
            starts = [integer(table + 4 + 4 * i, 4) for i in range(last - first)] + [end]
            for entry, begin, limit in zip(range(first, last), starts, starts[1:]):
                at = offset + begin
                assert data[at] == 12 and data[at + 1:at + 14] == b"TClonesArray\0"
                entries[f"{name}/{entry}"] = frame(at + 14, limit - begin - 14, name, entry, lengths[entry])
            assert table + 4 * (last - first + 2) == offset + size
    return keys, entries


def main(mode):
    if mode == "--check":
        assert json.loads(manifest.read_text())["producer_file"] == fingerprint()
        print("Memberwise producer hash verified without ROOT")
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    assert config("--version") == "6.40.04"
    with tempfile.TemporaryDirectory(prefix="froot-memberwise-clones-") as temporary:
        build = Path(temporary)
        exe = build / "producer"
        subprocess.run(["c++", *shlex.split(config("--cflags")), directory / "producer.cxx",
                        "-o", exe, *shlex.split(config("--libs")), "-lPhysics"], check=True)
        if mode == "--generate":
            subprocess.run([exe, "generate", fixture.name], cwd=directory, check=True)
        subprocess.run([exe, "verify", fixture], cwd=build, check=True)
        inventory = (build / "inventory.txt").read_text().splitlines()
    keys, entries = inspect(fixture.read_bytes(), inventory)
    result = {
        "root_version": config("--version"),
        "root_prefix": config("--prefix"),
        "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)",
        "environment": "repository flake.lock",
        "producer_file": fingerprint(),
        "inventory": inventory,
        "standalone_headers": keys,
        "entry_headers": entries,
        "mutations": {
            "negative_memberwise_count": keys["p4s"]["count"],
            "wrong_second_momentum_version": keys["p4s"]["actions"] + 4 * 10 + 40 + 4,
            "changed_event_six_transport": entries["p4s/6"]["frame"] + 14,
        },
    }
    if mode == "--verify":
        assert json.loads(manifest.read_text()) == result
    else:
        manifest.write_text(json.dumps(result, indent=2) + "\n")
    print("Pinned ROOT verified bypass flags, class versions, action groups, and collection values")


if __name__ == "__main__":
    main(sys.argv[1])
