#!/usr/bin/env python3
"""Build isolated ROOT dictionaries and verify custom streamer fixtures."""
import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

directory = Path(__file__).resolve().parent
root = directory.parents[2]
manifest_path = directory / "manifest.json"
versions = (1, 2)
fixtures = {version: directory / f"version-{version}.root" for version in versions}


def command(args, cwd=root):
    return subprocess.check_output([str(arg) for arg in args], cwd=cwd, text=True).strip()


def digest(path):
    data = path.read_bytes()
    return {"path": path.name, "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def dictionary(version, build):
    define = f"-DFROOT_RECORD_VERSION={version}"
    header = directory / "ExternalRecord.h"
    source = build / "dictionary.cxx"
    executable = build / "producer"
    command(["rootcling", "-f", source, define, header, directory / "LinkDef.h"], build)
    command([
        "c++", *shlex.split(command(["root-config", "--cflags"])), define,
        directory / "producer.cxx", directory / "ExternalRecord.cxx", source,
        "-o", executable, *shlex.split(command(["root-config", "--libs"])),
        "-lPhysics",
    ], build)
    return executable


def main(mode):
    if mode == "--check":
        manifest = json.loads(manifest_path.read_text())
        assert manifest["producer_files"] == [digest(fixtures[v]) for v in versions]
        print("Custom streamer producer hashes verified without ROOT")
        return
    if mode not in ("--generate", "--record-outputs", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-outputs|--verify|--check")
    assert command(["root-config", "--version"]) == "6.40.04"
    checksums = {}
    outputs = []
    with tempfile.TemporaryDirectory(prefix="froot-custom-streamer-") as temporary:
        executables = {}
        for version, fixture in fixtures.items():
            build = Path(temporary) / str(version)
            build.mkdir()
            executable = dictionary(version, build)
            executables[version] = executable
            if mode == "--generate":
                command([executable, "generate", fixture.name, "both"], directory)
            checksums[str(version)] = int(command([executable, "verify", fixture, "both"], build))
        for target in versions:
            source = 3 - target
            for kind in ("object", "tree"):
                output = Path(temporary) / f"version-{target}-{kind}.root"
                command([
                    "cargo", "run", "--locked", "--quiet", "--manifest-path",
                    directory / "consumer/Cargo.toml", "--", fixtures[source], output,
                    source, target, kind,
                ])
                checksum = int(command([executables[target], "verify", output, kind], output.parent))
                assert checksum == checksums[str(target)]
                outputs.append({"source_version": source, "target_version": target,
                                "kind": kind, **digest(output)})
    result = {
        "root_version": "6.40.04",
        "root_prefix": command(["root-config", "--prefix"]),
        "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)",
        "environment": "repository flake.lock",
        "producer_files": [digest(fixtures[v]) for v in versions],
        "checksums": checksums,
        "rust_outputs": outputs,
    }
    if mode != "--verify":
        manifest_path.write_text(json.dumps(result, indent=2) + "\n")
    else:
        assert json.loads(manifest_path.read_text()) == result
    print("Pinned ROOT verified two producer dictionaries and four cross-version Rust outputs")


if __name__ == "__main__":
    main(sys.argv[1])
