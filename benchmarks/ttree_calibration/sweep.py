#!/usr/bin/env python3
"""Sweep froot TTree read and writer limits independently on fixed ROOT inputs."""

import argparse
from dataclasses import asdict, dataclass
from datetime import datetime, timezone
from itertools import product
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "ttree_matrix"))
import matrix

EVENT_CAPS = (128, 512, 2048)
BYTE_TARGETS = (4 * 1024, 64 * 1024, 4 * 1024 * 1024)
BASKET_TARGETS = (128, 512, 2048)
SOURCE_BASKET_ROWS = 512
WRITER_INPUT_EVENTS = 512
WRITER_INPUT_BYTES = 64 * 1024


@dataclass(frozen=True)
class ReadBatch:
    events: int
    decoded_bytes: int


@dataclass(frozen=True)
class Basket:
    entries: int
    codec: str


def host_snapshot():
    cpus = sorted(os.sched_getaffinity(0))
    settings = {}
    for cpu in cpus:
        base = Path(f"/sys/devices/system/cpu/cpu{cpu}")
        relative = ("topology/core_id", "topology/thread_siblings_list", "cpufreq/scaling_driver",
                    "cpufreq/scaling_governor", "cpufreq/scaling_min_freq", "cpufreq/scaling_max_freq")
        settings[cpu] = {name: (base / name).read_text().strip() for name in relative if (base / name).is_file()}
    return {"captured_at_utc": datetime.now(timezone.utc).isoformat(),
            "load_average": os.getloadavg(), "pinned_cpu_settings": settings}


def measure(work, workers, env, source, mode, variants, trials, expected):
    samples = []
    for trial in range(trials):
        # Rotate the leading variant and alternate sweep direction. All
        # variants see the same input fingerprint and cache preparation.
        order = variants if trial % 2 == 0 else variants[::-1]
        for position, variant in enumerate(matrix.rotated(order, trial // 2)):
            sample = {"trial": trial + 1, "position": position + 1, "settings": asdict(variant)}
            args = [*workers["froot"], "read" if isinstance(variant, ReadBatch) else "write", *source.args()]
            output = work / "trial.root"
            try:
                sample["warm_attempt_ns"] = matrix.warm(source.path)
                if isinstance(variant, ReadBatch):
                    raw = matrix.command([*args, mode, 1, variant.events, 1, variant.decoded_bytes], env=env)
                    sample["measurement"] = matrix.measurement(raw)
                    actual = matrix.identity(sample["measurement"])
                else:
                    raw = matrix.command([*args, output, variant.codec, variant.entries,
                                          WRITER_INPUT_EVENTS, WRITER_INPUT_BYTES], env=env)
                    sample["measurement"] = matrix.measurement(raw)
                    checked = json.loads(matrix.command([*workers["ROOT"], "verify", source.family, output,
                                                        source.tree, source.branch, variant.codec, source.path], env=env))
                    sample["output"] = {"file": matrix.fingerprint(output), "ROOT_verification": checked}
                    actual = matrix.identity(checked)
                    if sample["measurement"]["rows"] != actual["rows"]:
                        raise ValueError("writer receipt differs from ROOT readback")
                if actual != expected:
                    raise ValueError(f"selected values differ from the reference: {actual} != {expected}")
                sample["status"] = "qualified"
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                sample.update(status="failed", reason=matrix.failure(error))
            finally:
                output.unlink(missing_ok=True)
            samples.append(sample)
    return {"expected": expected, "samples": samples}


def sweep(work, args):
    before = host_snapshot()
    print("Building pinned ROOT verifier and froot tuning worker", flush=True)
    workers, software = matrix.build(work)
    env = {**os.environ, "OPENBLAS_NUM_THREADS": "1", "OMP_NUM_THREADS": "1", "MKL_NUM_THREADS": "1"}
    reads = [ReadBatch(*pair) for pair in product(EVENT_CAPS, BYTE_TARGETS)]
    writes = [Basket(*pair) for pair in product(BASKET_TARGETS, ("raw", "zlib"))]
    result = {
        "froot_revision": matrix.command(["git", "rev-parse", "HEAD"]),
        "software": software, "environment": matrix.environment(work), "before": before,
        "harness": {str(path.relative_to(matrix.REPO)): matrix.fingerprint(path) for path in
                    (Path(__file__).resolve(), matrix.HERE / "matrix.py", matrix.HERE / "root_matrix.cxx",
                     matrix.REPO / "examples/bench_ttree.rs", matrix.REPO / "Cargo.lock", matrix.REPO / "flake.lock")},
        "settings": {"trials": args.trials, "source_basket_entries": SOURCE_BASKET_ROWS,
                     "writer_input_events": WRITER_INPUT_EVENTS, "writer_input_decoded_bytes": WRITER_INPUT_BYTES,
                     "workers": 1, "owner_limit_bytes": 64 * 1024 * 1024,
                     "cache": "whole-source warm-read attempt before every fresh worker",
                     "read": "open through final reduction; startup/imports excluded",
                     "write": "source open through destination sync and close; ROOT readback excluded"},
        "profiles": {},
    }
    for name, entries in (("startup", args.startup), ("sustained", args.sustained)):
        print(f"Tuning {name} with {entries} rows", flush=True)
        fixture = work / f"{name}.root"
        start = time.perf_counter_ns()
        matrix.command([*workers["ROOT"], "generate", fixture, entries, SOURCE_BASKET_ROWS, "jagged"], env=env)
        generation = {"entries": entries, "generation_ns": time.perf_counter_ns() - start}
        source = matrix.Source(name, "jagged", fixture, "ids")
        profile = {"source": {**matrix.fingerprint(fixture), **generation}, "read": {}}
        for mode in ("full", "project"):
            expected = matrix.baseline(workers, source, mode, SOURCE_BASKET_ROWS, env, generation)
            profile["read"][mode] = measure(work, workers, env, source, mode, reads, args.trials, expected)
        profile["write"] = measure(work, workers, env, source, "full", writes, args.trials,
                                   profile["read"]["full"]["expected"])
        result["profiles"][name] = profile
    result["after"] = host_snapshot()
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--storage-dir", type=Path)
    parser.add_argument("--trials", type=int, default=7)
    parser.add_argument("--startup", type=int, default=97)
    parser.add_argument("--sustained", type=int, default=98_317)
    args = parser.parse_args()
    if not (0 < args.trials <= 30 and 0 < args.startup < args.sustained <= 1_000_000):
        parser.error("use positive bounded trial and input sizes")
    with tempfile.TemporaryDirectory(prefix="froot-ttree-tune-", dir=args.storage_dir) as directory:
        result = sweep(Path(directory).resolve(), args)
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    samples = [sample for profile in result["profiles"].values()
               for case in (*profile["read"].values(), profile["write"]) for sample in case["samples"]]
    failed = sum(sample["status"] != "qualified" for sample in samples)
    print(f"{len(samples) - failed}/{len(samples)} tuning samples qualified")
    if failed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
