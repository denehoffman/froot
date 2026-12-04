#!/usr/bin/env python3
"""Generate and reopen ordinary TTree scalar leaves with pinned ROOT."""
import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

directory = Path(__file__).resolve().parent
repo = directory.parents[2]
fixture = directory / "events.root"
manifest = directory / "manifest.json"


def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def fingerprint(path):
    data = path.read_bytes()
    return {"file": path.name, "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def inspect(producer, path, selected=None):
    args = [producer, "verify", path]
    if selected:
        args.append(selected)
    lines = subprocess.check_output(args, text=True).splitlines()
    cases, baskets, classes = {}, {}, {}
    for line in lines:
        fields = line.split()
        if fields[0] == "basket":
            baskets.setdefault(fields[1], []).append([int(field) for field in fields[2:]])
        elif fields[0] == "class":
            leaf = fields[1]
            classes[leaf] = {"version": int(fields[2]), "checksum": int(fields[3]), "elements": []}
        elif fields[0] == "element":
            classes[leaf]["elements"].append(line.removeprefix("element "))
        else:
            name, type_name, leaf, width, unsigned, ranged, count, *bits = fields
            cases[name] = {"type": type_name, "leaf": leaf, "width": int(width),
                           "unsigned": bool(int(unsigned)), "ranged": bool(int(ranged)),
                           "baskets": int(count), "bits": bits}
    return {"cases": cases, "baskets": baskets, "classes": classes}


def main(mode):
    if mode == "--check":
        assert json.loads(manifest.read_text())["producer_file"] == fingerprint(fixture)
        print("Scalar producer hash verified without ROOT")
        return
    if mode not in ("--generate", "--record-layout", "--verify"):
        raise SystemExit("usage: verify.py --generate|--record-layout|--verify|--check")
    assert config("--version") == "6.40.04"
    with tempfile.TemporaryDirectory(prefix="froot-ttree-scalars-") as temporary:
        build = Path(temporary)
        producer = build / "producer"
        subprocess.run(["c++", *shlex.split(config("--cflags")), directory / "producer.cxx",
                        "-o", producer, *shlex.split(config("--libs"))], check=True)
        if mode == "--generate":
            subprocess.run([producer, "generate", fixture], check=True)
        source = inspect(producer, fixture)
        subprocess.run(["cargo", "test", "--locked", "--test", "ttree_scalars",
                        "every_scalar_writer_emits_the_declared_type_and_rejects_implicit_conversion"],
                       cwd=repo, env={**os.environ, "FROOT_SCALAR_FIXTURE_OUTPUT": str(build)}, check=True)
        outputs = {}
        for name, expected in source["cases"].items():
            output = build / (name + ".root")
            reopened = inspect(producer, output, name)
            assert reopened["cases"] == {name: {**expected, "baskets": 4}}
            leaf = expected["leaf"]
            assert reopened["classes"] == {leaf: source["classes"][leaf]}
            outputs[name] = {"file": fingerprint(output), **reopened}
    assert len(source["cases"]) == 11
    seek, _, first, _ = source["baskets"]["boolean"][1]
    assert first == 3
    header = fixture.read_bytes()[seek + 14:seek + 16]
    result = {
        "root_version": config("--version"),
        "root_prefix": config("--prefix"),
        "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)",
        "environment": "repository flake.lock",
        "producer_file": fingerprint(fixture),
        "producer": source,
        "mutations": {"entry_3_boolean_byte": seek + int.from_bytes(header, "big")},
        "writer": outputs,
    }
    if mode == "--verify":
        assert json.loads(manifest.read_text()) == result
    else:
        manifest.write_text(json.dumps(result, indent=2) + "\n")
    print("Pinned ROOT verified eleven scalar producer and writer profiles, including exact float bits")


if __name__ == "__main__":
    main(sys.argv[1])
