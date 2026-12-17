"""Run the bounded seeded corpora and their independent ROOT oracles."""

import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess

REPO = Path(__file__).resolve().parents[2]


def fingerprint(path):
    data = path.read_bytes()
    return {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def run(*command, timeout, capture=False, env=None):
    return subprocess.run(command, cwd=REPO, check=True, timeout=timeout, text=True,
                          stdout=subprocess.PIPE if capture else None, env=env).stdout


def export_test(target, output, output_variable):
    messages = run("cargo", "test", "--locked", "--offline", "--all-features",
                   "--test", target, "--no-run", "--message-format=json",
                   timeout=300, capture=True)
    executables = [message["executable"] for message in map(json.loads, messages.splitlines())
                   if message["reason"] == "compiler-artifact"
                   and message["target"]["name"] == target]
    if len(executables) != 1 or not executables[0]:
        raise RuntimeError(f"Cargo did not produce the {target} test executable")
    run(executables[0], timeout=20, env={**os.environ, output_variable: str(output)})


def root_oracle(directory, source, expected_version):
    version = run("root-config", "--version", timeout=10, capture=True).strip()
    if version != expected_version:
        raise RuntimeError(f"expected ROOT {expected_version}, found {version}")
    cflags = shlex.split(run("root-config", "--cflags", timeout=10, capture=True))
    libraries = shlex.split(run("root-config", "--libs", timeout=10, capture=True))
    executable = directory / "verify"
    run("c++", *cflags, source, *libraries, "-o", executable, timeout=120)
    return executable
