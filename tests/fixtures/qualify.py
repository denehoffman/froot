#!/usr/bin/env python3
"""Run the independent ROOT release-corpus checks without changing fixtures."""

import argparse
import hashlib
import json
from pathlib import Path
import platform
import subprocess
import sys

FIXTURES = Path(__file__).resolve().parent
REPO = FIXTURES.parents[1]
ROOT = "6.40.04"

TTREE = {
    "generate.py --verify": ("clones_dense", "clones_sparse", "physics", "physics_events", "root_keys", "ttree_i32"),
    "verify.py --verify": (
        "clones_memberwise", "clones_split", "clones_write", "codec_profiles", "conventional_records",
        "custom_streamers", "multi_file_writer", "path_writer", "physics_split", "physics_write", "ttree_counted",
        "ttree_fixed", "ttree_generated", "ttree_large", "ttree_lorentz_vectors", "ttree_lz4", "ttree_projection",
        "ttree_scalars", "ttree_strings", "ttree_user_info", "ttree_vectors", "ttree_write", "ttree_xz", "ttree_zlib",
        "ttree_zstd",
    ),
}
RNTUPLE = {
    "verify.py verify": ("mixed_rntuple_writer", "rntuple_codecs", "rntuple_shared"),
    "verify.py --verify": (
        "rntuple_aliases", "rntuple_attribute_write", "rntuple_attributes", "rntuple_choices", "rntuple_clones",
        "rntuple_composites", "rntuple_custom_streamers", "rntuple_deferred", "rntuple_discovery",
        "rntuple_generated", "rntuple_i32", "rntuple_indexes", "rntuple_native", "rntuple_split",
        "rntuple_streamed", "rntuple_strings", "rntuple_write",
    ),
}


def output(*args):
    return subprocess.check_output(args, cwd=REPO, text=True).strip()


def verify(family, checks):
    for invocation, directories in checks.items():
        script, flag = invocation.split()
        for name in directories:
            directory = FIXTURES / name
            path = (directory / script).relative_to(REPO)
            print(f"{family} {name}", flush=True)
            result = subprocess.run([sys.executable, "-B", str(path), flag], cwd=REPO, text=True, capture_output=True)
            manifests = {str(file.relative_to(REPO)): hashlib.sha256(file.read_bytes()).hexdigest()
                         for file in sorted(directory.glob("*manifest*.json"))}
            yield {"fixture": name, "script": str(path), "script_sha256": hashlib.sha256((REPO / path).read_bytes()).hexdigest(),
                   "manifests": manifests, "mode": flag, "exit_code": result.returncode,
                   "stdout": result.stdout.strip(), "stderr": result.stderr.strip()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    version = output("root-config", "--version")
    if version != ROOT:
        parser.error(f"expected ROOT {ROOT}, found {version}")
    report = {
        "revision": output("git", "rev-parse", "HEAD"),
        "platform": platform.platform(), "Python": platform.python_version(),
        "ROOT": version, "ROOT_prefix": output("root-config", "--prefix"),
        "rustc": output("rustc", "-vV"), "CXX": output("c++", "--version").splitlines()[0],
        "locks": {name: hashlib.sha256((REPO / name).read_bytes()).hexdigest() for name in ("Cargo.lock", "flake.lock")},
        "ttree": list(verify("TTree", TTREE)),
        "rntuple": list(verify("RNTuple", RNTUPLE)),
    }
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    for family in ("ttree", "rntuple"):
        passed = sum(case["exit_code"] == 0 for case in report[family])
        print(f"{family}: {passed}/{len(report[family])} independent checks passed")
    return int(any(case["exit_code"] for family in ("ttree", "rntuple") for case in report[family]))


if __name__ == "__main__":
    sys.exit(main())
