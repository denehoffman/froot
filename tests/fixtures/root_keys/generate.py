#!/usr/bin/env python3
"""Run inside `direnv exec .`; --verify checks the committed corpus without regenerating it."""
import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

directory = Path(__file__).resolve().parent

def verify_hashes():
    manifest = json.loads((directory / "manifest.json").read_text())
    for fixture in manifest["fixtures"]:
        data = (directory / fixture["path"]).read_bytes()
        if len(data) != fixture["size_bytes"] or hashlib.sha256(data).hexdigest() != fixture["sha256"]:
            raise SystemExit(f"Fixture hash/size differs: {fixture['path']}")
    print("Committed fixture hashes verified without ROOT")

if sys.argv[1:] == ["--check"]:
    verify_hashes()
    raise SystemExit(0)

def root_config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()

if root_config("--version") != "6.40.04":
    raise SystemExit("The producer must be pinned ROOT 6.40.04; use direnv exec .")
mode = {(): "generate", ("--verify",): "verify", ("--directories",): "generate-directories"}.get(tuple(sys.argv[1:]))
if mode is None:
    raise SystemExit("usage: generate.py [--verify|--check|--directories]")
with tempfile.TemporaryDirectory(prefix="froot-root-keys-") as temporary:
    executable = Path(temporary) / "producer"
    subprocess.run(["c++", *shlex.split(root_config("--cflags")), str(directory / "producer.cxx"),
                    "-o", str(executable), *shlex.split(root_config("--libs"))], check=True)
    subprocess.run([str(executable), mode, "."], cwd=directory, check=True)

fixtures = []
for name in ("keys", "empty"):
    path = directory / f"{name}.root"
    keys = []
    inventory = directory / f"{name}.inventory.tsv"
    for line in inventory.read_text().splitlines():
        values = line.split("\t")
        key = dict(zip(("name", "title", "class", "cycle", "key_version", "offset", "record_bytes", "key_bytes", "object_bytes", "kept"), values))
        for field in ("cycle", "key_version", "offset", "record_bytes", "key_bytes", "object_bytes", "kept"):
            key[field] = int(key[field])
        keys.append(key)
    inventory.unlink()
    data = path.read_bytes()
    fixtures.append({"path": path.name, "sha256": hashlib.sha256(data).hexdigest(), "size_bytes": len(data),
                     "file_version": int.from_bytes(data[4:8], "big"), "keys": keys})

directory_records = []
inventory = directory / "directories.inventory.tsv"
for line in inventory.read_text().splitlines():
    values = line.split("\t")
    if values[0] == "directory":
        directory_records.append(dict(zip(("offset", "parent_offset", "key_list_offset", "key_list_bytes", "key_count"), map(int, values[1:]))))
        directory_records[-1]["keys"] = []
    else:
        fields = ("directory_offset", "name_hex", "title_hex", "class_hex", "cycle", "key_version", "offset", "parent_offset", "record_bytes", "key_bytes", "object_bytes", "kept", "timestamp_raw", "root_class_hex")
        key = dict(zip(fields, values[1:]))
        for field in fields:
            if not field.endswith("_hex"):
                key[field] = int(key[field])
        owner = next(record for record in directory_records if record["offset"] == key["directory_offset"])
        owner["keys"].append(key)
inventory.unlink()
data = (directory / "directories.root").read_bytes()
fixtures.append({"path": "directories.root", "sha256": hashlib.sha256(data).hexdigest(), "size_bytes": len(data),
                 "file_version": int.from_bytes(data[4:8], "big"), "directories": directory_records})

manifest = {"producer": {"root_version": "6.40.04", "prefix": root_config("--prefix"),
                         "features": root_config("--features"), "cflags": root_config("--cflags"),
                         "compiler": subprocess.check_output(["c++", "--version"], text=True).splitlines()[0],
                         "platform": "x86_64-unknown-linux-gnu", "environment": "repository flake.lock"},
            "compression_setting": 0, "layouts": {"file_positions": "32-bit", "directory_version": 5, "key_version": 4},
            "expected_payloads": {"same;1": "first title", "same;2": "second title", "histogram_bin_2": 3.5, "long_title": "x" * 300},
            "oracle": "producer.cxx reopens every file without recovery and reads each payload",
            "exclusions": ["payload decoding in froot", "large file positions", "compression decoding"],
            "fixtures": fixtures}
manifest_path = directory / "manifest.json"
if mode == "verify":
    committed = json.loads(manifest_path.read_text())
    if committed["fixtures"] != fixtures:
        raise SystemExit("Committed hashes or ROOT key inventory differ")
    print("Pinned ROOT readback and committed hashes/inventories verified")
else:
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
