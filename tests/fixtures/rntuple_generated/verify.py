#!/usr/bin/env python3
"""Replay the RNTuple corpus and optionally verify generated files with pinned ROOT."""

import argparse
import json
from pathlib import Path
import sys
import tempfile

DIRECTORY = Path(__file__).resolve().parent
sys.path.insert(0, str(DIRECTORY.parent))
from seeded_replay import export_test, fingerprint, root_oracle, run

MANIFEST = DIRECTORY / "manifest.json"
TRACE = DIRECTORY / "mutations.tsv"
ROOT_VERSION = "6.40.04"
ROOT_REVISION = "1211eda93010f26710eafd527d1e66921bffdf8e"
SELECTED_SEEDS = (0, 23, 0xC0DE)
PRODUCERS = {
    "rntuple_aliases/producer.root": "rntuple_aliases/oracle.cxx",
    "rntuple_attributes/producer.root": "rntuple_attributes/oracle.cxx",
    "rntuple_choices/producer.root": "rntuple_choices/oracle.cxx",
    "rntuple_deferred/producer.root": "rntuple_deferred/oracle.cxx",
    "rntuple_i32/checksummed.root": "rntuple_i32/producer.cxx",
    "rntuple_streamed/producer.root": "rntuple_streamed/oracle.cxx",
}


def valid_cases(output, oracle):
    for seed in SELECTED_SEEDS:
        for profile in ("raw", "zlib"):
            prefix = output / f"{seed:016x}-{profile}"
            root, expected = prefix.with_suffix(".root"), prefix.with_suffix(".txt")
            artifacts = {path.suffix[1:]: fingerprint(path) for path in (root, expected)}
            if any(item["bytes"] >= 64 * 1024 for item in artifacts.values()):
                raise RuntimeError(f"generated artifact exceeds the corpus bound: {prefix.name}")
            if oracle:
                run(oracle, root, expected, profile, timeout=15)
            rows, attributes = map(int, expected.read_text().splitlines()[0].split())
            yield {"seed": f"{seed:#018x}", "profile": profile, "rows": rows,
                   "attribute_rows": attributes, "artifacts": artifacts}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group(required=True)
    modes.add_argument("--check", action="store_true", help="replay recorded evidence without ROOT")
    modes.add_argument("--verify", action="store_true", help="also run the pinned ROOT oracle")
    modes.add_argument("--record", action="store_true", help="replace evidence after the oracle passes")
    args = parser.parse_args()

    with tempfile.TemporaryDirectory(prefix="froot-rntuple-generated-") as temporary:
        scratch = Path(temporary)
        output = scratch / "cases"
        output.mkdir()
        export_test("rntuple_generated", output, "FROOT_RNTUPLE_GENERATED_OUTPUT")
        oracle = root_oracle(scratch, DIRECTORY / "verify.cxx", ROOT_VERSION) if args.verify or args.record else None
        trace = output / TRACE.name
        report = {
            "root_version": ROOT_VERSION,
            "source_revision": ROOT_REVISION,
            "environment": "repository flake.lock",
            "valid_generator": "tests/rntuple_generated.rs",
            "fixtures": {base: {**fingerprint(DIRECTORY.parent / base), "producer": producer}
                         for base, producer in PRODUCERS.items()},
            "mutation_trace": {**fingerprint(trace), "cases": len(trace.read_text().splitlines()) - 1},
            "valid_cases": list(valid_cases(output, oracle)),
        }
        if args.record:
            TRACE.write_bytes(trace.read_bytes())
            MANIFEST.write_text(json.dumps(report, indent=2) + "\n")
        elif TRACE.read_bytes() != trace.read_bytes() or json.loads(MANIFEST.read_text()) != report:
            raise SystemExit("generated RNTuple corpus differs from its recorded evidence")
    print("Pinned ROOT verified the generated RNTuple corpus" if oracle
          else "Generated RNTuple outputs and mutation trace matched the manifest")


if __name__ == "__main__":
    main()
