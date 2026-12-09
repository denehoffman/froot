#!/usr/bin/env python3
"""Replay the bounded TTree corpus and optionally check output with pinned ROOT."""

import argparse
import json
from pathlib import Path
import sys
import tempfile

DIRECTORY = Path(__file__).resolve().parent
sys.path.insert(0, str(DIRECTORY.parent))
from seeded_replay import export_test, fingerprint, root_oracle, run

FIXTURES = DIRECTORY.parent
MANIFEST = DIRECTORY / "manifest.json"
TRACE = DIRECTORY / "mutations.tsv"
ROOT_VERSION = "6.40.04"
SELECTED_SEEDS = (0, 23, 0xC0DE)
SOURCES = (
    "root_keys/keys.root",
    "physics/physics.root",
    "ttree_user_info/events.root",
    "ttree_counted/events.root",
    "codec_profiles/payloads.root",
)


def profile_report(output, oracle):
    cases = []
    for seed in SELECTED_SEEDS:
        for codec in ("raw", "zlib"):
            prefix = output / f"{seed:016x}-{codec}"
            profiles = prefix.with_suffix(".root")
            counted = prefix.with_suffix(".counted.root")
            values = prefix.with_suffix(".txt")
            result = {label: fingerprint(path)
                      for label, path in (("profiles", profiles), ("counted", counted),
                                          ("expected_values", values))}
            if any(item["bytes"] > 65536 for item in result.values()):
                raise RuntimeError(f"generated case exceeds the fixture bound: {prefix.name}")
            if oracle:
                run(oracle, profiles, counted, values, codec, timeout=15)
            cases.append({"seed": f"{seed:#018x}", "codec": codec,
                          "rows": int(values.read_text().splitlines()[0]), "artifacts": result})
    return cases


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--check", action="store_true", help="replay the recorded hashes without ROOT")
    modes.add_argument("--verify", action="store_true", help="also run the pinned ROOT oracle")
    modes.add_argument("--record", action="store_true", help="replace evidence after the oracle passes")
    args = parser.parse_args()

    with tempfile.TemporaryDirectory(prefix="froot-ttree-generated-") as directory:
        temp = Path(directory)
        output = temp / "cases"
        output.mkdir()
        export_test("ttree_generated", output, "FROOT_GENERATED_OUTPUT")
        oracle = root_oracle(temp, DIRECTORY / "verify.cxx", ROOT_VERSION) if args.verify or args.record else None
        trace = output / "mutations.tsv"
        report = {
            "root_version": ROOT_VERSION,
            "environment": "repository flake.lock",
            "valid_generator": "tests/ttree_generated.rs",
            "mutated_sources": {name: {**fingerprint(FIXTURES / name),
                                       "producer": str((Path(name).parent / "producer.cxx"))}
                                for name in SOURCES},
            "mutation_trace": {**fingerprint(trace), "cases": len(trace.read_text().splitlines()) - 1},
            "valid_cases": profile_report(output, oracle),
        }
        if args.record:
            TRACE.write_bytes(trace.read_bytes())
            MANIFEST.write_text(json.dumps(report, indent=2) + "\n")
        elif trace.read_bytes() != TRACE.read_bytes() or report != json.loads(MANIFEST.read_text()):
            raise SystemExit("generated TTree corpus differs from its recorded evidence")
    print("Pinned ROOT verified the generated TTree corpus" if oracle
          else "Generated TTree outputs and mutation trace matched the manifest")


if __name__ == "__main__":
    main()
