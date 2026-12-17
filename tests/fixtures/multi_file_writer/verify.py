#!/usr/bin/env python3
"""Regenerate or independently verify coordinated ROOT output."""
import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

DIRECTORY = Path(__file__).resolve().parent
REPOSITORY = DIRECTORY.parents[2]
MANIFEST = DIRECTORY / "manifest.json"
PRODUCER = DIRECTORY / "producer.root"


def root_config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def inspect(executable, mode, path):
    data = path.read_bytes()
    lines = subprocess.check_output([executable, mode, path], text=True).splitlines()
    return {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(), "keys": lines}


def main(mode):
    if mode == "--check":
        expected = json.loads(MANIFEST.read_text())["producer"]["sha256"]
        assert hashlib.sha256(PRODUCER.read_bytes()).hexdigest() == expected
        print("ROOT producer fixture hash verified")
        return
    if mode not in ("--generate", "--verify"):
        raise SystemExit("usage: verify.py --generate|--verify|--check")
    assert root_config("--version") == "6.40.04"
    with tempfile.TemporaryDirectory(prefix="froot-multi-") as temporary:
        temporary = Path(temporary)
        executable = temporary / "oracle"
        subprocess.run(["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "verify.cxx",
                        "-o", executable, *shlex.split(root_config("--libs"))], check=True)
        if mode == "--generate":
            subprocess.run([executable, "generate", PRODUCER], check=True)
        producer = inspect(executable, "producer", PRODUCER)
        subprocess.run(["cargo", "test", "--locked", "--all-features", "--test", "multi_file_writer",
                        "nested_directories_and_cycles_have_a_shared_namespace"], cwd=REPOSITORY,
                       env={**os.environ, "FROOT_MULTI_OUTPUT": str(temporary)}, check=True)
        outputs = {profile: inspect(executable, "output", temporary / f"{profile}.root")
                   for profile in ("raw", "zlib")}
        if mode == "--verify":
            subprocess.run(
                ["cargo", "test", "--locked", "--offline", "--all-features", "--test", "writer_budget"],
                cwd=REPOSITORY, env={**os.environ, "FROOT_WRITER_BUDGET_OUTPUT": str(temporary)},
                check=True,
            )
            for profile in ("raw", "zlib", "strings", "counted", "flush"):
                name = f"budget-{profile}"
                subprocess.run([executable, name, temporary / f"{name}.root"], check=True)
    result = {"root_version": root_config("--version"), "environment": "repository flake.lock",
              "producer": producer, "outputs": outputs}
    if mode == "--generate":
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    else:
        assert json.loads(MANIFEST.read_text()) == result
    print("Pinned ROOT verified nested directories, key cycles, StreamerInfo, and all tree and object values")


if __name__ == "__main__":
    main(sys.argv[1])
