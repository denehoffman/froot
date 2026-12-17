#!/usr/bin/env python3
"""Replay every unstable froot extended configuration against its fixed input."""

import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import tempfile
from types import SimpleNamespace

import propose
from sweep import HERE, host_snapshot, matrix


def investigate(work, source_report):
    rows = list(propose.reference_rows(source_report, None))
    unstable = [row for row in rows if row["engine"] == "froot" and row["measurements"]["stability"] == "unstable"]
    if not unstable:
        raise ValueError("the reference contains no unstable froot configurations")
    settings = source_report["settings"]
    startup, sustained = settings["generated_entries"]
    args = SimpleNamespace(startup=startup, sustained=sustained, batch=settings["batch_entries"],
                           repeats=settings["pinned_fixture_passes_per_trial"], trials=7)
    before = host_snapshot()
    print("Building pinned ROOT verifier and phase-instrumented froot worker", flush=True)
    workers, software = matrix.build(work)
    fixtures, generations = matrix.sources(work, args, workers["ROOT"])
    sources = {source.name: source for source in fixtures}
    env = {**os.environ, "OPENBLAS_NUM_THREADS": "1", "OMP_NUM_THREADS": "1", "MKL_NUM_THREADS": "1"}
    report = {
        "captured_at_utc": datetime.now(timezone.utc).isoformat(),
        "froot_revision": matrix.command(["git", "rev-parse", "HEAD"]),
        "software": software, "environment": matrix.environment(work), "before": before,
        "settings": {**settings, "trials": args.trials, "selection": "unstable froot configurations"},
        "harness": {str(path.relative_to(matrix.REPO)): matrix.fingerprint(path) for path in
                    (Path(__file__).resolve(), HERE / "sweep.py", HERE / "propose.py", matrix.HERE / "matrix.py",
                     matrix.HERE / "root_matrix.cxx", matrix.REPO / "examples/bench_ttree.rs",
                     matrix.REPO / "Cargo.lock", matrix.REPO / "flake.lock")},
        "profiles": {},
    }
    propose.comparable([source_report, report])
    for (name, phase, mode), cases in propose.groups(unstable, ("profile", "phase", "mode")).items():
        source = sources[name]
        original = source_report["profiles"][name]
        if matrix.fingerprint(source.path) != original["source"]["hash"] or source.passes != original["passes"]:
            raise ValueError(f"fixture or pass count changed for {name}")
        print(f"Replaying {name} {phase} {mode}", flush=True)
        replay_source = {"hash": original["source"]["hash"], "generation": generations.get(name),
                         "path": (str(source.path.relative_to(matrix.REPO))
                                  if source.path.is_relative_to(matrix.REPO) else source.path.name)}
        profile = report["profiles"].setdefault(name, {**original, "source": replay_source, "read": {}, "write": {}})
        expected = original[phase][mode]["expected"]
        codec = mode if phase == "write" else None
        engines = [("froot", case["threads"]) for case in cases]
        profile[phase][mode] = matrix.trials(work, args, workers, env, source, mode, engines,
                                             expected, output_codec=codec)
    report["after"] = host_snapshot()
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--initial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--storage-dir", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="froot-ttree-investigate-", dir=args.storage_dir) as directory:
        report = investigate(Path(directory).resolve(), propose.load(args.initial))
    report["initial_report"] = {"name": args.initial.name,
                                "uncompressed_sha256": propose.fingerprint(args.initial, uncompressed=True)}
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    samples = [sample for profile in report["profiles"].values() for phase in ("read", "write")
               for data in profile[phase].values() for sample in data["samples"]]
    failures = sum(sample["status"] != "qualified" for sample in samples)
    print(f"{len(samples) - failures}/{len(samples)} investigation samples qualified")
    if failures:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
