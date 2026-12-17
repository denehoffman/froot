#!/usr/bin/env python3
"""Regenerate or verify the pinned ROOT linked attribute fixture."""

import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

DIRECTORY = Path(__file__).resolve().parent
MANIFEST = DIRECTORY / "manifest.json"
PRODUCER = DIRECTORY / "producer.root"
QUERIES = DIRECTORY / "queries.tsv"
VERSION = "6.40.04"
REVISION = "1211eda93010f26710eafd527d1e66921bffdf8e"


def root_config(option):
    return subprocess.check_output(["root-config", option], text=True).strip()


def fingerprint(path):
    data = path.read_bytes()
    return {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def main(mode):
    if mode == "--check":
        manifest = json.loads(MANIFEST.read_text())
        assert manifest["producer"] == fingerprint(PRODUCER)
        assert manifest["queries"] == fingerprint(QUERIES)
        return
    if mode not in ("--generate", "--verify"):
        raise SystemExit("usage: verify.py --generate|--verify|--check")

    assert root_config("--version") == VERSION
    with tempfile.TemporaryDirectory(prefix="froot-rntuple-attributes-") as temporary:
        oracle = Path(temporary) / "oracle"
        subprocess.run(
            ["c++", *shlex.split(root_config("--cflags")), DIRECTORY / "oracle.cxx",
             "-o", oracle, *shlex.split(root_config("--libs"))],
            check=True,
        )
        if mode == "--generate":
            subprocess.run([oracle, "generate", PRODUCER], check=True, stdout=subprocess.DEVNULL)
        records = subprocess.check_output([oracle, "verify", PRODUCER], encoding="utf-8").splitlines()
        queries = subprocess.check_output([oracle, "queries", PRODUCER], encoding="utf-8")
    if mode == "--generate":
        QUERIES.write_text(queries, encoding="utf-8")
    else:
        assert QUERIES.read_text(encoding="utf-8") == queries
    observed = {
        "root_version": VERSION,
        "source_revision": REVISION,
        "environment": "repository flake.lock",
        "producer": fingerprint(PRODUCER),
        "queries": fingerprint(QUERIES),
        "sets_and_rows": records,
    }
    if mode == "--verify":
        assert json.loads(MANIFEST.read_text()) == observed
    else:
        MANIFEST.write_text(json.dumps(observed, ensure_ascii=False, indent=2) + "\n")
    print("Pinned ROOT verified linked sets, stored ranges, native values, and query memberships")


if __name__ == "__main__":
    main(sys.argv[1])
