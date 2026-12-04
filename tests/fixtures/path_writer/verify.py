#!/usr/bin/env python3
"""Qualify fresh publications made through the Linux path writer."""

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
ORACLE = DIRECTORY.parent / "ttree_write" / "verify.cxx"
ROOT_VERSION = "6.40.04"
CASES = (
    ("created.root", "refuse_existing", "file_sync", 6),
    ("replacement.root", "replace_existing", "published", 19),
)


def root_config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def compile_oracle(executable):
    if root_config("--version") != ROOT_VERSION:
        raise SystemExit(f"Pinned ROOT {ROOT_VERSION} required")
    subprocess.run(
        ["c++", *shlex.split(root_config("--cflags")), ORACLE, "-o", executable,
         *shlex.split(root_config("--libs"))],
        check=True,
    )


def main(mode):
    with tempfile.TemporaryDirectory(prefix="froot-path-writer-") as temporary:
        temporary = Path(temporary)
        output = temporary / "output"
        output.mkdir()
        executable = temporary / "verify"
        if mode != "--check":
            compile_oracle(executable)
        subprocess.run(
            ["cargo", "test", "--locked", "--test", "path_writer",
             "root_readback_outputs_are_published_by_both_policies", "--", "--exact"],
            cwd=REPOSITORY,
            env={**os.environ, "FROOT_PATH_WRITER_OUTPUT": str(output)},
            check=True,
        )
        outputs = {}
        for name, policy, durability, entries in CASES:
            path = output / name
            if mode != "--check":
                subprocess.run([executable, path, str(entries)], check=True)
            data = path.read_bytes()
            outputs[name] = {
                "policy": policy,
                "durability": durability,
                "entries": entries,
                "size_bytes": len(data),
                "sha256": hashlib.sha256(data).hexdigest(),
            }
    result = {
        "oracle_root_version": ROOT_VERSION,
        "environment": "repository flake.lock",
        "tree_name": "events",
        "branch_name": "value.I",
        "basket_target_entries": 3,
        "outputs": outputs,
    }
    if mode == "--generate":
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    elif json.loads(MANIFEST.read_text()) != result:
        raise SystemExit("Path writer output differs from the recorded manifest")
    print("Published file hashes verified" if mode == "--check" else
          "Pinned ROOT verified finalized output from both synchronization modes")


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in ("--check", "--verify", "--generate"):
        raise SystemExit("usage: verify.py --check|--verify|--generate")
    main(sys.argv[1])
