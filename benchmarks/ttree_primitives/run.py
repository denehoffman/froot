#!/usr/bin/env python3
"""Benchmark equivalent primitive TTree reads and file-synchronized writes."""

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import shlex
import statistics
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
REPOSITORY = HERE.parents[1]
ENGINES = ("froot", "ROOT", "uproot")
OPERATIONS = ("read", "write")
PROFILES = {"startup": 4096, "sustained": 1_048_593}
BATCH_ENTRIES = 16_384
COMPRESSION_LEVEL = 4
OWNER_BUDGET = 64 * 1024 * 1024


def invoke(command, *, env=None):
    return subprocess.run(command, cwd=REPOSITORY, env=env, text=True, capture_output=True,
                          check=True, timeout=180)


def text(command, *, env=None):
    return invoke(command, env=env).stdout.strip()


def fingerprint(path):
    with path.open("rb") as source:
        return {"sha256": hashlib.file_digest(source, "sha256").hexdigest(),
                "size_bytes": path.stat().st_size}


def expected_reduction(entries):
    # The fixture values form a period of 8192. Calculate the full-period
    # contribution independently of the workers' row and batch loops.
    period = 8192
    values = [(index * 73 + 19) % period - 4096 for index in range(period)]
    periods, remainder = divmod(entries, period)
    period_sum = sum(values)
    period_weighted = sum((index + 1) * value for index, value in enumerate(values))
    tail = values[:remainder]
    return {
        "entries": entries,
        "sum": periods * period_sum + sum(tail),
        "weighted_sum": (
            periods * period_weighted
            + period * period_sum * periods * (periods - 1) // 2
            + sum((periods * period + index + 1) * value for index, value in enumerate(tail))
        ),
    }


def checked_measurement(operation, measured, expected, verification=None):
    sample = {"measurement": measured, "valid": False}
    if verification is not None:
        sample["verification"] = verification
    if (
        type(measured.get("elapsed_ns")) is not int or measured["elapsed_ns"] <= 0
        or type(measured.get("rss_kib")) is not int or measured["rss_kib"] <= 0
    ):
        sample["error"] = "missing or invalid elapsed time or fresh-process RSS"
    elif measured.get("reduction") != expected:
        sample["error"] = "worker reduction differs from the expected selected values"
    elif operation == "write" and (
        verification is None or verification.get("finalized") is not True
        or verification.get("reduction") != expected
    ):
        sample["error"] = "independent ROOT validation did not qualify the output"
    else:
        sample["valid"] = True
    return sample


def spread(values):
    median = statistics.median(values)
    return {"median": median, "min": min(values), "max": max(values),
            "mad": statistics.median(abs(value - median) for value in values)}


def summarize(samples, logical_bytes):
    valid = [sample["measurement"] for sample in samples if sample["valid"]]
    summary = {"valid_trials": len(valid), "invalid_trials": len(samples) - len(valid)}
    if valid:
        summary["elapsed_ns"] = spread([sample["elapsed_ns"] for sample in valid])
        summary["entries_per_second"] = spread([
            sample["reduction"]["entries"] * 1e9 / sample["elapsed_ns"] for sample in valid
        ])
        summary["logical_MB_per_second"] = spread([
            logical_bytes * 1000 / sample["elapsed_ns"] for sample in valid
        ])
        for metric in ("setup_ns", "first_batch_ns", "finish_ns", "input_preparation_ns",
                       "rss_kib", "accounted_peak_bytes"):
            values = [sample[metric] for sample in valid if sample.get(metric) is not None]
            if values:
                summary[metric] = spread(values)
    return summary


def build(directory):
    root_version = text(["root-config", "--version"])
    if root_version != "6.40.04":
        raise SystemExit(f"Expected ROOT 6.40.04, found {root_version}")
    cflags = shlex.split(text(["root-config", "--cflags"]))
    libs = shlex.split(text(["root-config", "--libs"]))
    root = directory / "root-primitives"
    invoke(["c++", "-O3", *cflags, HERE / "root_primitives.cxx", "-o", root, *libs])
    cargo_flags = ["--locked", "--release", "--no-default-features", "--features", "zlib"]
    target = directory / "cargo"
    invoke(["cargo", "build", *cargo_flags, "--target-dir", target, "--example", "bench_primitives"])
    return (
        root, target / "release" / "examples" / "bench_primitives",
        {"ROOT": root_version, "root_prefix": text(["root-config", "--prefix"]),
         "cxx": text(["c++", "--version"]).splitlines()[0],
         "root_cflags": cflags, "root_libraries": libs, "cxx_optimization": "-O3",
         "cargo": text(["cargo", "--version"]), "rustc": text(["rustc", "-vV"]),
         "cargo_flags": cargo_flags, "rustflags": os.environ.get("RUSTFLAGS"),
         "froot_dependencies": text(["cargo", "tree", "--locked", "--no-default-features",
                                     "--features", "zlib", "--edges", "normal"])},
    )


def environment(directory):
    cpuinfo = Path("/proc/cpuinfo").read_text().splitlines()
    memory = Path("/proc/meminfo").read_text().splitlines()
    cgroup = next((line[3:] for line in Path("/proc/self/cgroup").read_text().splitlines()
                   if line.startswith("0::")), "/")
    controls = Path("/sys/fs/cgroup") / cgroup.lstrip("/")
    cpu_max = controls / "cpu.max"
    memory_max = controls / "memory.max"
    return {
        "platform": platform.platform(),
        "machine": platform.machine(),
        "cpu_model": next(line.split(":", 1)[1].strip()
                          for line in cpuinfo if line.startswith("model name")),
        "affinity_cpus": sorted(os.sched_getaffinity(0)),
        "cpu_quota": cpu_max.read_text().strip() if cpu_max.is_file() else None,
        "memory_limit": memory_max.read_text().strip() if memory_max.is_file() else None,
        "host_memory": memory[0].split(":", 1)[1].strip(),
        "storage_filesystem": text(["stat", "-f", "-c", "%T", directory]),
        "storage_mount": text(["findmnt", "--noheadings", "--output", "FSTYPE,SOURCE",
                               "--target", directory]),
    }


def warm(path):
    start = time.perf_counter_ns()
    with path.open("rb") as source:
        while source.read(1024 * 1024):
            pass
    return time.perf_counter_ns() - start


def error_message(error):
    if isinstance(error, (subprocess.CalledProcessError, subprocess.TimeoutExpired)):
        output = error.stderr or error.stdout or ""
        if isinstance(output, bytes):
            output = output.decode(errors="replace")
        return f"{type(error).__name__}: {output.strip() or str(error)}"
    return f"{type(error).__name__}: {error}"


def measure(command, root, operation, path, entries, expected, env):
    sample = {}
    if operation == "read":
        sample["cache_preparation_ns"] = warm(path)
    arguments = [operation, path, str(entries), str(BATCH_ENTRIES), str(COMPRESSION_LEVEL)]
    try:
        measured = json.loads(invoke([*command, *arguments], env=env).stdout)
        sample.update(checked_measurement(operation, measured, expected))
        if operation == "write":
            result = json.loads(text([root, "verify-output", path, str(entries), str(BATCH_ENTRIES),
                                      str(COMPRESSION_LEVEL)]))
            result["file"] = fingerprint(path)
            sample.update(checked_measurement(operation, measured, expected, result))
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired, OSError, ValueError) as error:
        sample.update({"valid": False, "error": error_message(error)})
    return sample


def engine_order(trial):
    orders = (ENGINES, ENGINES[::-1], ("ROOT", "uproot", "froot"),
              ("froot", "uproot", "ROOT"), ("uproot", "froot", "ROOT"),
              ("ROOT", "froot", "uproot"))
    return orders[trial % len(orders)]


def run(directory, args):
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        raise SystemExit("This benchmark records Linux x86-64 process and storage metrics")
    worker_env = {**os.environ, "OPENBLAS_NUM_THREADS": "1", "OMP_NUM_THREADS": "1",
                  "MKL_NUM_THREADS": "1", "NUMEXPR_NUM_THREADS": "1"}
    root, rust, software = build(directory)
    python = [args.python, HERE / "uproot_primitives.py"]
    software["python"] = json.loads(text([*python, "versions"], env=worker_env))
    for package, pinned in (line.split("==") for line in (HERE / "requirements.txt").read_text().splitlines()):
        if software["python"].get(package) != pinned:
            raise ValueError(f"{package} must match benchmark requirements ({pinned})")
    main = {
        "captured_at_utc": datetime.now(timezone.utc).isoformat(),
        "froot_revision": text(["git", "rev-parse", "HEAD"]),
        "runtime_tree_modified": bool(text(["git", "status", "--porcelain", "--", "src", "Cargo.toml", "Cargo.lock"])),
        "sources": {str(path.relative_to(REPOSITORY)): fingerprint(path) for path in [
            HERE / "run.py", HERE / "root_primitives.cxx", HERE / "uproot_primitives.py",
            HERE / "requirements.txt", REPOSITORY / "examples" / "bench_primitives.rs",
            REPOSITORY / "Cargo.lock", REPOSITORY / "flake.lock",
        ]},
        "software": software,
        "environment": environment(directory),
        "settings": {
            "trial_count": args.trials,
            "profiles": {name: getattr(args, name) for name in PROFILES},
            "batch_and_write_basket_entries": BATCH_ENTRIES,
            "writer_compression": "zlib",
            "compression_level": COMPRESSION_LEVEL,
            "froot_owner_limit_bytes": OWNER_BUDGET,
            "tree": "events",
            "selected": {"value": "i32"},
            "source_additional_branches": {"unused": "i32"},
            "write_completion": "finalized with file data and metadata synchronized",
            "read_cache": "fresh-process warm attempt, whole input pre-read before each trial",
            "read_timing": "file open and preparation through full reduction, before teardown",
            "write_timing": "destination creation and setup through finalization, file sync and close",
            "write_input": "same complete native int32 input prepared and reduced before file timing",
            "startup_phase": "from open to prepared scan or declared writer; first result includes its reduction",
            "counter_notes": {
                "storage_bytes": "Linux /proc/self/io read_bytes and write_bytes around the operation",
                "source_requested_bytes": "froot exact-range requests or uproot source requests",
                "source_fetched_bytes": "froot successfully completed exact ranges or ROOT TFile bytes read",
                "stored_basket_bytes": "ROOT branch compressed disk bytes including basket key headers",
            },
            "rss": "fresh worker /proc/self/status VmHWM in KiB after measured operation",
            "threads": "single-worker; ROOT read cache off; uproot MemmapSource, trivial executors and caches off",
            "write_settings": {
                "froot": "exact basket entry target; explicit file-sync probe and final sync",
                "ROOT": "AutoSave and AutoFlush off; explicit basket flush per chunk; ordinary ROOT Write and Close sync",
                "uproot": "mktree and extend per chunk; basket capacity 10, resize factor 10; explicit fsync after close",
            },
            "logical_MB": 1_000_000,
            "MiB": 1_048_576,
        },
        "profiles": {},
    }
    commands = {"froot": [rust], "ROOT": [root], "uproot": python}
    for profile in PROFILES:
        entries = getattr(args, profile)
        expected = expected_reduction(entries)
        fixture = directory / f"{profile}.root"
        fixture_args = [fixture, str(entries), str(BATCH_ENTRIES), str(COMPRESSION_LEVEL)]
        start = time.perf_counter_ns()
        invoke([root, "generate", *fixture_args])
        generation_ns = time.perf_counter_ns() - start
        inventory = json.loads(text([root, "verify-fixture", *fixture_args]))
        if inventory["reduction"] != expected:
            raise ValueError("ROOT producer fixture differs from the reference reduction")
        profile_data = {"expected": expected, "logical_bytes": entries * 4,
                        "fixture": {"file": fingerprint(fixture), "inventory": inventory,
                                    "generation_wall_ns": generation_ns},
                        "samples": [], "summary": {}}
        for operation in OPERATIONS:
            for trial in range(args.trials):
                for position, engine in enumerate(engine_order(trial)):
                    path = fixture if operation == "read" else directory / f"{profile}-{engine}-{trial}.root"
                    sample = measure(commands[engine], root, operation, path, entries, expected, worker_env)
                    profile_data["samples"].append({"operation": operation, "trial": trial + 1,
                                                     "position": position + 1, "engine": engine, **sample})
                    if operation == "write":
                        path.unlink(missing_ok=True)
            profile_data["summary"][operation] = {
                engine: summarize([sample for sample in profile_data["samples"]
                                   if sample["operation"] == operation and sample["engine"] == engine],
                                  profile_data["logical_bytes"])
                for engine in ENGINES
            }
        main["profiles"][profile] = profile_data
    return main


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--python", type=Path, default=Path(sys.executable),
                        help="Python with the pinned benchmark requirements")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--storage-dir", type=Path, help="existing directory for temporary benchmark files")
    parser.add_argument("--trials", default=7, type=int)
    for profile, entries in PROFILES.items():
        parser.add_argument(f"--{profile}", default=entries, type=int)
    args = parser.parse_args()
    if args.trials <= 0 or not 0 < args.startup <= args.sustained <= 10_000_000:
        parser.error("positive trials and 0 < startup <= sustained <= 10000000 are required")
    args.python = args.python.absolute()
    with tempfile.TemporaryDirectory(prefix="froot-ttree-bench-", dir=args.storage_dir) as directory:
        report = run(Path(directory), args)
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    samples = [sample for profile in report["profiles"].values() for sample in profile["samples"]]
    invalid = sum(not sample["valid"] for sample in samples)
    print(f"{len(samples) - invalid}/{len(samples)} trials qualified. Report saved to {args.output}")
    return 1 if invalid else 0


if __name__ == "__main__":
    sys.exit(main())
