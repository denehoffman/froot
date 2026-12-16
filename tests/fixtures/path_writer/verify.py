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
    ("created.root", "refuse_existing", "file_sync", 6, 3, False),
    ("replacement.root", "replace_existing", "published", 19, 3, False),
    ("cancelled_after_publish.root", "refuse_existing", "published", 3, 2, True),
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


def verify_skims():
    """Reopen the path writer's schema, collection and historical outputs in ROOT."""
    if root_config("--version") != ROOT_VERSION:
        raise SystemExit(f"Pinned ROOT {ROOT_VERSION} required")
    checks = (
        ("path_writer/verify_skim.C", None),
        ("path_writer/verify_mixed.C", None),
        ("path_writer/verify_rntuple_skim.C", None),
        ("path_writer/verify_directory.C", "directory-skim.root"),
        ("path_writer/verify_objects.C", "typed-objects.root"),
        ("histogram/verify.C", "histograms.root"),
        ("plots/verify.C", None),
        ("histogram/verify_historical.C", None),
        ("ttree_legacy/verify_historical.C", None),
        ("ttree_resident/verify_resident.C", None),
    )
    with tempfile.TemporaryDirectory(prefix="froot-skims-") as directory:
        subprocess.run(
            ["cargo", "test", "--locked", "--test", "path_writer", "--test", "histogram",
             "--test", "plots", "--test", "ttree_resident"],
            cwd=REPOSITORY,
            env={**os.environ, "FROOT_SKIM_OUTPUT": directory,
                 "FROOT_HISTOGRAM_OUTPUT": str(Path(directory) / "histograms.root")},
            check=True,
        )
        for macro, filename in checks:
            target = Path(directory) / filename if filename else Path(directory)
            path = (DIRECTORY.parent / macro).relative_to(REPOSITORY)
            subprocess.run(
                ["root", "-l", "-b", "-q", f"{path}({json.dumps(str(target))})"],
                cwd=REPOSITORY,
                check=True,
            )


def main(mode):
    if mode == "--skims":
        return verify_skims()

    with tempfile.TemporaryDirectory(prefix="froot-path-writer-") as temporary:
        temporary = Path(temporary)
        output = temporary / "output"
        output.mkdir()
        late_output = temporary / "late_output"
        late_output.mkdir()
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
        subprocess.run(
            ["cargo", "test", "--locked", "--lib",
             "writer::path::tests::cancellation_during_publication_keeps_the_published_target_and_skips_directory_sync",
             "--", "--exact"],
            cwd=REPOSITORY,
            env={**os.environ, "FROOT_CANCELLED_PATH_OUTPUT": str(late_output)},
            check=True,
        )
        outputs = {}
        for name, policy, durability, entries, basket_entries, cancelled in CASES:
            path = (late_output if cancelled else output) / name
            if mode != "--check":
                subprocess.run([executable, path, str(entries)], check=True)
            data = path.read_bytes()
            outputs[name] = {
                "policy": policy,
                "durability": durability,
                "directory_synced": durability == "published" and not cancelled,
                "cancelled": cancelled,
                "basket_target_entries": basket_entries,
                "entries": entries,
                "size_bytes": len(data),
                "sha256": hashlib.sha256(data).hexdigest(),
            }
    result = {
        "oracle_root_version": ROOT_VERSION,
        "environment": "repository flake.lock",
        "tree_name": "events",
        "branch_name": "value.I",
        "outputs": outputs,
    }
    if mode == "--generate":
        MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    elif json.loads(MANIFEST.read_text()) != result:
        raise SystemExit("Path writer output differs from the recorded manifest")
    if mode == "--verify":
        verify_skims()
    print("Published file hashes verified" if mode == "--check" else
          "Pinned ROOT verified synchronized and cancelled-after-publication output")


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in ("--check", "--verify", "--generate", "--skims"):
        raise SystemExit("usage: verify.py --check|--verify|--generate|--skims")
    main(sys.argv[1])
