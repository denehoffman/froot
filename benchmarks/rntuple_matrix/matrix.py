#!/usr/bin/env python3
"""Measure and independently qualify native, streamed, and attribute RNTuple work."""

import argparse
from datetime import datetime, timezone
import importlib.metadata
import json
import os
from pathlib import Path
import shlex
import struct
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
PRIMITIVES = HERE.parent / "ttree_primitives"
sys.path.insert(0, str(PRIMITIVES))
from run import checked_measurement, engine_order, environment, error_message, fingerprint, summarize, warm

FAMILIES = ("native", "streamed", "attributes")
OPERATIONS = ("full", "project", "write")
ROOT_VERSION = "6.40.04"
MASK = (1 << 64) - 1


def command(args, *, env=None, timeout=180):
    return subprocess.run([str(arg) for arg in args], cwd=REPO, env=env, timeout=timeout,
                          text=True, capture_output=True, check=True).stdout.strip()


def bits(value):
    return struct.unpack("<Q", struct.pack("<d", value))[0]


def expected(family, mode, size):
    """Compute the signed, floating-point and range values from the producer contract."""
    result = dict.fromkeys(("entries", "words", "logical_bytes", "digest"), 0)

    def add(entry, values):
        digest = entry + 1
        for value, width in values:
            digest = ((digest * 1_000_003) ^ (value + width)) & MASK
            result["words"] += 1
            result["logical_bytes"] += width
        result["entries"] += 1
        result["digest"] = (result["digest"] + digest) & MASK

    project = mode == "project"
    if not (family == "attributes" and project):
        for row in range(size):
            identifier = (73 * row) % 8192 - 4096
            if family == "streamed":
                words = [(bits(row * 0.25 - 150), 8)]
                if not project:
                    words += [(bits(-row * 0.5 + 0.25), 8), (bits(row * 0.125), 8),
                              (row % 997 + 1, 4), ((row % 2) << 20, 4)]
            else:
                words = [(identifier & 0xffffffff, 4)]
                if family == "native" and not project:
                    count = (row * 17 + row // 11) % 6
                    words.append((count, 8))
                    for hit in range(count):
                        words += [((identifier + hit) & 0xffffffff, 4),
                                  ((-identifier - hit - 1) & 0xffffffff, 4)]
            add(row, words)
    if family == "attributes":
        for row, start in enumerate(range(0, size, 11)):
            end = start if row % 5 == 0 else min(size, start + 11)
            if project:
                if size // 4 <= start < end <= (3 * size) // 4:
                    add(row, [(row, 8)])
            else:
                add(size + row, [(start, 8), (end, 8), (((row * 7) % 257 - 128) & 0xffffffff, 4)])
    return result


def build(work):
    version = command(["root-config", "--version"])
    if version != ROOT_VERSION:
        raise ValueError(f"expected ROOT {ROOT_VERSION}, found {version}")
    cflags = shlex.split(command(["root-config", "--cflags"]))
    libs = shlex.split(command(["root-config", "--libs"]))
    root = work / "root-rntuple"
    command(["c++", "-O3", *cflags, HERE / "root_rntuple.cxx", *libs, "-lROOTDataFrame", "-o", root])
    cargo_flags = ["--locked", "--release", "--no-default-features", "--features", "zlib"]
    target = REPO / "target" / "rntuple-matrix"
    command(["cargo", "build", *cargo_flags, "--target-dir", target, "--example", "bench_rntuple"], timeout=300)
    pins = dict(line.split("==") for line in (PRIMITIVES / "requirements.txt").read_text().splitlines())
    installed = {package: importlib.metadata.version(package) for package in pins}
    if pins != installed:
        raise ValueError(f"benchmark Python environment differs from the primitive pins: {installed}")
    return {
        "froot": [target / "release/examples/bench_rntuple"], "ROOT": [root], "RDataFrame": [root],
        "uproot": [sys.executable, "-B", HERE / "uproot_rntuple.py"],
    }, {
        "ROOT": version, "ROOT_prefix": command(["root-config", "--prefix"]),
        "CXX": command(["c++", "--version"]).splitlines()[0], "CXX_optimization": "-O3",
        "ROOT_cflags": cflags, "ROOT_libraries": [*libs, "-lROOTDataFrame"],
        "rustc": command(["rustc", "-vV"]), "Cargo": command(["cargo", "--version"]),
        "Cargo_flags": cargo_flags, "RUSTFLAGS": os.environ.get("RUSTFLAGS"),
        "Python": sys.version, "Python_packages": installed,
    }


def profile(work, workers, env, family, label, count, args):
    source = work / f"{family}-{label}.root"
    started = time.perf_counter_ns()
    command([*workers["ROOT"], "generate", family, source, count, args.batch], env=env)
    generation_ns = time.perf_counter_ns() - started
    output = json.loads(command([*workers["ROOT"], "verify", family, source, count], env=env))
    if output.get("finalized") is not True or output["reduction"] != expected(family, "full", count):
        raise ValueError(f"invalid generated {family} fixture")
    result = {"owner_entries": count, "source": {"file": fingerprint(source), "generation_ns": generation_ns,
                                               "ROOT_verification": output}, "operations": {}}
    for op in OPERATIONS:
        want = expected(family, op, count)
        samples = []
        qualified = {"froot", "ROOT"}
        if family == "native":
            qualified.update(("uproot", "RDataFrame"))
        unavailable = {
            "uproot": {"streamed": "uproot 5.7.7 raises NotImplementedError for the stored unsplit RStreamerField.",
                       "attributes": "uproot 5.7.7 does not expose the linked attribute anchor as a readable field or key."}.get(family),
            "RDataFrame": {
                "streamed": "The pinned RDataFrame source does not expose the unsplit position column.",
                "attributes": "No qualified equivalent linked attribute-set workflow.",
            }.get(family),
        }
        for trial in range(args.trials):
            order = list(engine_order(trial))
            if "RDataFrame" in qualified:
                order.insert(trial % 4, "RDataFrame")
            for position, engine in enumerate((engine for engine in order if engine in qualified), 1):
                sample = {"engine": engine, "trial": trial + 1, "position": position, "valid": False}
                destination = work / f"{family}-{label}-{engine}-{trial}.root"
                try:
                    sample["cache_preparation_ns"] = warm(source)
                    mode = f"rdf-{op}" if engine == "RDataFrame" else op
                    worker = [*workers[engine], mode, family, source, args.batch]
                    if op == "write":
                        worker.append(destination)
                    measured = json.loads(command(worker, env=env))
                    sample["measurement"] = measured
                    verification = None
                    if op == "write":
                        verification = json.loads(command([*workers["ROOT"], "verify", family, destination, count], env=env))
                        verification["file"] = fingerprint(destination)
                    sample.update(checked_measurement(op, measured, want, verification))
                except (OSError, ValueError, subprocess.SubprocessError) as error:
                    sample["error"] = error_message(error)
                finally:
                    destination.unlink(missing_ok=True)
                samples.append(sample)
        result["operations"][op] = {
            "expected": want, "samples": samples,
            "unavailable": {engine: reason for engine, reason in unavailable.items() if engine not in qualified},
            "summary": {engine: summarize([sample for sample in samples if sample["engine"] == engine],
                                          want["logical_bytes"]) for engine in order if engine in qualified},
        }
    return result


def run(work, args):
    env = {**os.environ, **dict.fromkeys(("OPENBLAS_NUM_THREADS", "OMP_NUM_THREADS", "MKL_NUM_THREADS", "NUMEXPR_NUM_THREADS"), "1")}
    workers, software = build(work)
    sources = [HERE / name for name in ("matrix.py", "root_rntuple.cxx", "uproot_rntuple.py")]
    sources += [PRIMITIVES / "run.py", PRIMITIVES / "requirements.txt", HERE.parent / "ttree_matrix/uproot_matrix.py",
                REPO / "examples/bench_rntuple.rs", REPO / "Cargo.lock", REPO / "flake.lock"]
    measurements = {}
    for family in FAMILIES:
        for label, count in (("startup", args.startup), ("sustained", args.sustained)):
            name = f"{family}-{label}"
            try:
                measurements[name] = profile(work, workers, env, family, label, count, args)
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                measurements[name] = {"owner_entries": count, "error": error_message(error)}
    return {
        "captured_at_utc": datetime.now(timezone.utc).isoformat(),
        "froot_revision": command(["git", "rev-parse", "HEAD"]),
        "runtime_tree_modified": bool(command(["git", "status", "--porcelain", "--", "src", "Cargo.toml", "Cargo.lock"])),
        "sources": {str(path.relative_to(REPO)): fingerprint(path) for path in sources},
        "software": software, "environment": environment(work),
        "settings": {
            "trials": args.trials, "batch_entries": args.batch, "froot_page_entries": min(128, args.batch),
            "froot_owner_budget_bytes": 64 * 1024 * 1024, "froot_decoded_batch_bytes": 4 * 1024 * 1024,
            "ROOT_unzipped_page_bytes": 1024, "ROOT_cluster_entries": args.batch,
            "RDataFrame_Snapshot": {"unzipped_page_bytes": 1024, "page_merging": False,
                                    "zipped_cluster_target_bytes": 128 * 1024 * 1024,
                                    "max_unzipped_cluster_bytes": 1280 * 1024 * 1024},
            "compression": "zlib level 4, with per-engine raw fallback",
            "write_completion": "new file finalized, file data and metadata synchronized, destination closed",
            "read_timing": "open and preparation through last consumed value",
            "write_timing": "source open and destination setup through streaming copy, finalization, file sync and close",
            "cache": {
                "OS": "fresh workers, whole source pre-read before each trial as a warm attempt",
                "ROOT": "direct reader cluster cache and implicit multithreading disabled",
                "RDataFrame": "internal defaults with one slot",
                "uproot": "MemmapSource, object and array caches disabled, synchronous executors",
            },
            "RSS": "Linux VmHWM in KiB for the fresh worker lifetime",
            "logical_MB": 1_000_000, "workers": 1,
            "selections": {
                "native": {"full": "id, hit count and both coordinates per hit", "project": "id"},
                "streamed": {"full": "X, Y, Z, TObject unique ID and persisted bits", "project": "X after class decode"},
                "attributes": {"full": "owner ids plus linked start, end and code", "project": "IDs of linked rows contained by the middle-half owner range"},
            },
        },
        "profiles": measurements,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--storage-dir", type=Path)
    parser.add_argument("--trials", type=int, default=7)
    parser.add_argument("--startup", type=int, default=129)
    parser.add_argument("--sustained", type=int, default=32_785)
    parser.add_argument("--batch", type=int, default=512)
    args = parser.parse_args()
    if not (args.trials > 0 and 32 <= args.startup <= args.sustained <= 1_000_000 and 1 <= args.batch <= 4096):
        parser.error("expected positive trials, 32 <= startup <= sustained <= 1000000, and 1 <= batch <= 4096")
    with tempfile.TemporaryDirectory(prefix="froot-rntuple-bench-", dir=args.storage_dir) as work:
        report = run(Path(work), args)
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    failed_profiles = [name for name, result in report["profiles"].items() if "error" in result]
    samples = [sample for result in report["profiles"].values() for op in result.get("operations", {}).values()
               for sample in op["samples"]]
    passed = sum(sample["valid"] for sample in samples)
    print(f"{passed}/{len(samples)} samples qualified. Report saved to {args.output}")
    if failed_profiles:
        print(f"Fixture verification failed for {', '.join(failed_profiles)}", file=sys.stderr)
    return int(bool(failed_profiles) or passed != len(samples))


if __name__ == "__main__":
    sys.exit(main())
