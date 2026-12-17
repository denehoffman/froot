#!/usr/bin/env python3
"""Qualify conventional StreamerInfo records with the pinned ROOT dictionary."""
import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

directory = Path(__file__).resolve().parent
root = directory.parents[2]
fixture = directory / "records.root"
measurements = directory / "measurements.root"
manifest_path = directory / "manifest.json"


def command(args, cwd=root):
    return subprocess.check_output([str(arg) for arg in args], cwd=cwd, text=True).strip()


def config(flag):
    return command(["root-config", flag])


def digest(path):
    data = path.read_bytes()
    return {"file": path.name, "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def main(mode):
    if mode == "--check":
        saved = json.loads(manifest_path.read_text())
        assert saved["producer_file"] == digest(fixture)
        assert saved["measurements"] == digest(measurements)
        print("Conventional record producer hash verified without ROOT")
        return
    if mode not in ("--generate", "--producer-only", "--record-outputs", "--verify"):
        raise SystemExit("usage: verify.py --generate|--producer-only|--record-outputs|--verify|--check")
    assert config("--version") == "6.40.04"

    with tempfile.TemporaryDirectory(prefix="froot-conventional-records-") as temporary:
        build = Path(temporary)
        executable = build / "producer"
        dictionary = build / "dictionary.cxx"
        command(["rootcling", "-f", dictionary, directory / "Records.h", directory / "LinkDef.h"], build)
        command(["c++", *shlex.split(config("--cflags")), directory / "producer.cxx",
                 dictionary, "-o", executable, *shlex.split(config("--libs"))], build)
        if mode in ("--generate", "--producer-only"):
            command([executable, "generate", fixture.name, "both"], directory)
            command([executable, "generate", measurements.name, "measurements"], directory)
        layout = command([executable, "verify", measurements, "measurements"], build)
        declarations = command([executable, "verify", fixture, "both"], build)
        if mode == "--producer-only":
            print(declarations)
            return
        outputs = []
        for kind in ("object", "tree", "skim"):
            output = build / f"{kind}.root"
            command(["cargo", "run", "--locked", "--quiet", "--example",
                     "write_conventional", "--", fixture, output, kind])
            expected = "tree" if kind == "skim" else kind
            assert command([executable, "verify", output, expected], build) == declarations
            outputs.append(digest(output))
        output = build / "measurements.root"
        subprocess.run(
            ["cargo", "test", "--locked", "--quiet", "--test", "conventional_records",
             "write_conventional_scalars_arrays_and_repeated_children"],
            cwd=root, env={**os.environ, "FROOT_MEASUREMENTS_OUTPUT": str(output)}, check=True,
        )
        assert command([executable, "verify", output, "measurements"], build) == layout
        outputs.append(digest(output))
    result = {
        "root_version": config("--version"),
        "root_prefix": config("--prefix"),
        "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)",
        "environment": "repository flake.lock",
        "producer_file": digest(fixture),
        "measurements": digest(measurements),
        "declarations": [line.split() for line in declarations.splitlines()],
        "rust_outputs": outputs,
    }
    if mode == "--verify":
        assert json.loads(manifest_path.read_text()) == result
    else:
        manifest_path.write_text(json.dumps(result, indent=2) + "\n")
    print("Pinned ROOT verified conventional inherited and embedded standalone and event records")


if __name__ == "__main__":
    main(sys.argv[1])
