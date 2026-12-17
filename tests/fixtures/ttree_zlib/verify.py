#!/usr/bin/env python3
"""Check pinned ROOT file/basket compression and independently reopen Rust outputs."""
import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import zlib

directory = Path(__file__).resolve().parent
repo = directory.parents[2]
fixture = directory / "events.root"
manifest = directory / "manifest.json"


def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def fingerprint(path):
    data = path.read_bytes()
    return {"file": path.name, "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def unit(data, seek, extent):
    def integer(at, width=4):
        return int.from_bytes(data[seek + at:seek + at + width], "big")

    assert integer(0) == extent
    logical = integer(6)
    key = integer(14, 2)
    physical = extent - key
    block_bytes = []
    if physical != logical:
        assert physical < logical
        start = seek + key
        end = seek + extent
        decoded = 0
        while start < end:
            assert data[start:start + 3] == b"ZL\x08"
            nbytes = int.from_bytes(data[start + 3:start + 6], "little")
            expected = int.from_bytes(data[start + 6:start + 9], "little")
            block_end = start + 9 + nbytes
            assert start < block_end <= end
            decoder = zlib.decompressobj()
            output = decoder.decompress(data[start + 9:block_end])
            assert decoder.eof and not decoder.unused_data and len(output) == expected
            block_bytes.append({"offset": start, "stored": nbytes, "decoded": expected})
            decoded += expected
            start = block_end
        assert decoded == logical
    return {"seek": seek, "extent": extent, "key": key, "decoded": logical, "blocks": block_bytes}


def inspect(oracle, path, mode):
    data = path.read_bytes()
    lines = subprocess.check_output([oracle, "verify", path, mode], text=True).splitlines()
    result = {"fingerprint": fingerprint(path), "trees": {}, "baskets": {}, "totals": {}}
    for line in lines:
        kind, *fields = line.split()
        if kind == "streamer":
            result[kind] = unit(data, *map(int, fields))
        elif kind == "object":
            name, seek, extent = fields
            result.setdefault("objects", {})[name] = unit(data, int(seek), int(extent))
        elif kind == "tree":
            name, seek, extent, key, decoded, rows = fields
            record = unit(data, int(seek), int(extent))
            assert (record["key"], record["decoded"]) == (int(key), int(decoded))
            result["trees"][name] = {"entries": int(rows), **record}
        elif kind == "totals":
            name, *totals = fields
            result["totals"][name] = list(map(int, totals))
        elif kind == "basket":
            name, seek, extent, first, last = fields
            record = unit(data, int(seek), int(extent))
            offset = int(seek) + record["key"] - 5
            payload = int.from_bytes(data[offset:offset + 4], "big") - record["key"]
            result["baskets"].setdefault(name, []).append({
                "entries": [int(first), int(last)], "data_bytes": payload, **record,
            })
    assert result["streamer"]["blocks"]
    assert all(tree["blocks"] for tree in result["trees"].values())
    for name, totals in result["totals"].items():
        baskets = result["baskets"].get(name, [])
        decoded = sum(basket["key"] + basket["decoded"] for basket in baskets)
        stored = sum(basket["extent"] for basket in baskets)
        assert totals == [decoded, stored, decoded, stored], (name, totals, decoded, stored)
    return result


def provenance(*args):
    command = ["cargo", "tree", "--locked", "--prefix", "none", "--format", "{p} [{f}]", *args]
    return subprocess.check_output(command, text=True, cwd=repo).replace(f" ({repo})", "").splitlines()


def main(mode):
    if mode == "--check":
        assert json.loads(manifest.read_text())["producer"]["fingerprint"] == fingerprint(fixture)
        print("Zlib producer hash verified without ROOT")
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    assert config("--version") == "6.40.04"
    with tempfile.TemporaryDirectory(prefix="froot-ttree-zlib-") as temporary:
        build = Path(temporary)
        oracle = build / "producer"
        subprocess.run(["c++", *shlex.split(config("--cflags")), directory / "producer.cxx",
                        "-o", oracle, *shlex.split(config("--libs")), "-lPhysics"], check=True)
        if mode == "--generate":
            subprocess.run([oracle, "generate", fixture.name], cwd=directory, check=True)
        source = inspect(oracle, fixture, "producer")
        parallel = build / "parallel"
        parallel.mkdir()
        write_profiles = ["cargo", "test", "--locked", "--no-default-features", "--features", "zlib",
                          "--test", "ttree_zlib", "zlib_writer_emits_scalar_record_empty_and_object_profiles"]
        for output, use_parallel in ((build, "0"), (parallel, "1")):
            subprocess.run(write_profiles, cwd=repo, check=True,
                           env={**os.environ, "FROOT_ZLIB_FIXTURE_OUTPUT": str(output),
                                "FROOT_ZLIB_PARALLEL_FIXTURE": use_parallel})
        outputs = {name: inspect(oracle, build / (name + ".root"), name)
                   for name in ("scalar", "records", "empty", "object")}
        parallel_records = inspect(oracle, parallel / "records.root", "records")
        assert parallel_records == outputs["records"]
    multiblock, = [b for b in source["baskets"]["events"] if len(b["blocks"]) == 2]
    first, second = multiblock["blocks"]
    assert first["decoded"] == 0xffffff and first["decoded"] % 4 != 0
    assert not outputs["scalar"]["baskets"]["events"][0]["blocks"]
    assert all(b["blocks"] for b in outputs["scalar"]["baskets"]["events"][1:])
    records, = outputs["records"]["baskets"]["records"]
    assert len(records["blocks"]) == 2
    assert records["data_bytes"] < records["blocks"][0]["decoded"] < records["decoded"]
    assert "empty" not in outputs["empty"]["baskets"]
    assert outputs["object"]["objects"]["p4"]["blocks"]
    result = {
        "root_version": config("--version"),
        "root_prefix": config("--prefix"),
        "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)",
        "environment": "repository flake.lock",
        "runtime_zlib_dependency_features": provenance("--edges", "normal", "--no-default-features", "--features", "zlib"),
        "raw_dependency_features": provenance("--edges", "normal", "--no-default-features"),
        "test_oracle_dependency_features": provenance("--edges", "normal,dev", "--no-default-features", "--features", "zlib"),
        "producer": source,
        "writer": outputs,
        "parallel_record_writer": {
            "workers": 2,
            "in_flight_bytes": 3_000_000,
            "fingerprint": parallel_records["fingerprint"],
        },
        "mutations": {
            "first_method": first["offset"] + 2,
            "first_stored_high_byte": first["offset"] + 5,
            "first_output_middle_byte": first["offset"] + 7,
            "second_adler_last_byte": second["offset"] + 9 + second["stored"] - 1,
        },
    }
    if mode == "--verify":
        assert json.loads(manifest.read_text()) == result
    else:
        manifest.write_text(json.dumps(result, indent=2) + "\n")
    print("Pinned ROOT verified compressed metadata, parallel multiblock output, raw fallback and empty trees")


if __name__ == "__main__":
    main(sys.argv[1])
