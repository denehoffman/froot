#!/usr/bin/env python3
"""Regenerate or verify pinned objectwise TClonesArray output evidence."""
import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

directory = Path(__file__).resolve().parent
root = directory.parents[2]
reference = directory.parent / "clones_sparse" / "sparse.root"
declarations = root / "src/writer/clones_metadata.rs"
manifest_path = directory / "manifest.json"
mode = sys.argv[1:]


def digest(path):
    data = path.read_bytes()
    return {"size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


inputs = {str(path.relative_to(root)): digest(path) for path in (reference, declarations)}
if mode == ["--check"]:
    assert json.loads(manifest_path.read_text())["inputs"] == inputs
    print("Clones writer declaration and producer hashes verified without ROOT")
    raise SystemExit(0)
if mode not in ([], ["--verify"]):
    raise SystemExit("usage: verify.py [--check|--verify]")


def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def compile_root(source, output):
    subprocess.run(
        ["c++", *shlex.split(config("--cflags")), str(source), "-o", str(output),
         *shlex.split(config("--libs"))], check=True,
    )


assert config("--version") == "6.40.04"
outputs = []
with tempfile.TemporaryDirectory(prefix="froot-clones-output-") as temporary:
    temporary = Path(temporary)
    exporter = temporary / "metadata"
    verifier = temporary / "verify"
    candidate = temporary / "declarations.rs"
    compile_root(directory.parent / "ttree_write" / "metadata.cxx", exporter)
    compile_root(directory / "verify.cxx", verifier)
    subprocess.run([exporter, reference, candidate, "TClonesArray"], check=True)
    candidate.write_text(candidate.read_text().replace("{Class, Element, Counter}", "{Class, Element}"))
    subprocess.run(["rustfmt", candidate], check=True)
    assert candidate.read_bytes() == declarations.read_bytes()

    cases = [
        ("object", name, element, 1, "buffer", 0)
        for name, element in (("p4s", "p4s"), ("v3s", "v3s"), ("empty", "p4s"),
                              ("holes", "p4s"), ("dense", "p4s"))
    ]
    cases += [
        ("tree", name, name, entries, flush, baskets)
        for name in ("p4s", "v3s")
        for entries, flush, baskets in ((0, "buffer", 0), (9, "buffer", 3), (9, "flush", 5))
    ]
    for number, (kind, name, element, entries, flush, baskets) in enumerate(cases):
        path = temporary / f"output-{number}.root"
        subprocess.run(
            ["cargo", "run", "--locked", "--quiet", "--example", "write_clones", "--",
             reference, path, kind, name, element, str(entries), flush], cwd=root, check=True,
        )
        subprocess.run([verifier, reference, path, kind, name, str(entries), str(baskets)], check=True)
        outputs.append({
            "kind": kind, "name": name, "element_field": element, "entries": entries,
            "append_entries": 4, "basket_entries": 3, "flush": flush, "baskets": baskets,
            **digest(path),
        })

manifest = {
    "root_version": config("--version"),
    "root_prefix": config("--prefix"),
    "source_revision": "ROOT v6-40-04 (1211eda93010f26710eafd527d1e66921bffdf8e)",
    "environment": "repository flake.lock",
    "inputs": inputs,
    "oracle": "ROOT reopens fresh output and compares all slots, coordinates, properties, declarations and event counts",
    "outputs": outputs,
}
if mode:
    saved = json.loads(manifest_path.read_text())
    assert saved["inputs"] == inputs and saved["outputs"] == outputs
else:
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
print(f"Pinned ROOT verified {len(outputs)} standalone and unsplit clones output profiles")
