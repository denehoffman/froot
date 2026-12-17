#!/usr/bin/env python3
"""Run and qualify the extended TTree workflows in fresh processes."""

import argparse
from dataclasses import dataclass
from datetime import datetime, timezone
import importlib.metadata
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
FIXTURES = REPO / "tests" / "fixtures"
PRIMITIVES = HERE.parent / "ttree_primitives"
sys.path.insert(0, str(PRIMITIVES))
from run import environment, fingerprint, spread, warm

RESULT = ("rows", "words", "logical_bytes", "digest")
ROOT_VERSION = "6.40.04"
MASK = (1 << 64) - 1
SELECTIONS = {
    "jagged": {"full": "n, ids[n], flags[n]", "project": "n and ids[n]",
               "filter": "n and ids[n] for rows with n >= 2", "counter": "stored n only"},
    "mixed": {"full": "n, ids[n], flags[n], UserInfo list name and named note",
              "project": "n and ids[n], plus the UserInfo list name and named note"},
    "metadata": {"full": "UserInfo list name and note name/title in list order"},
    "catalog": {"full": "run directory: key name, cycle, and TObjString bytes ordered by name and cycle"},
    "physics": {"full": "E, Px, Py, Pz", "project": "E"},
    "vectors": {"full": "length and E, Px, Py, Pz for each vector element", "project": "length and element E"},
    "clones": {"full": "slot extent and validity, then E, Px, Py, Pz for occupied slots",
               "project": "slot extent and validity, then E for occupied slots"},
    "automatic": {"full": "ordinal, energy, base run, point channel and x", "project": "ordinal"},
    "custom1": {"full": "id, energy and momentum x/y/z", "project": "id"},
    "custom2": {"full": "id, energy and momentum x/y/z", "project": "id"},
}


@dataclass(frozen=True)
class Source:
    name: str
    family: str
    path: Path
    branch: str
    passes: int = 1
    uproot: bool = False
    write: bool = False
    tree: str = "events"

    def args(self):
        return [self.family, self.path, self.tree, self.branch]


def command(args, *, cwd=REPO, env=None, timeout=180):
    return subprocess.run([str(arg) for arg in args], cwd=cwd, env=env, timeout=timeout,
                          check=True, capture_output=True, text=True).stdout.strip()


def versions():
    wanted = dict(line.split("==") for line in (PRIMITIVES / "requirements.txt").read_text().splitlines())
    actual = {name: importlib.metadata.version(name) for name in wanted}
    if actual != wanted:
        raise ValueError(f"benchmark Python environment differs from the primitive pins: {actual}")
    return actual


def build(work):
    root_version = command(["root-config", "--version"])
    if root_version != ROOT_VERSION:
        raise ValueError(f"expected ROOT {ROOT_VERSION}, got {root_version}")
    flags = shlex.split(command(["root-config", "--cflags"]))
    libraries = shlex.split(command(["root-config", "--libs"]))
    custom = FIXTURES / "custom_streamers"
    conventional = FIXTURES / "conventional_records"
    vectors = FIXTURES / "ttree_lorentz_vectors"
    root = work / "root_matrix"
    command(["rootcling", "-f", "records.cxx", conventional / "Records.h", conventional / "LinkDef.h"], cwd=work)
    command(["rootcling", "-f", "external.cxx", "-DFROOT_RECORD_VERSION=2",
             custom / "ExternalRecord.h", custom / "LinkDef.h"], cwd=work)
    command(["rootcling", "-f", "vectors.cxx", vectors / "PhysicsVector.h", vectors / "LinkDef.h"], cwd=work)
    command(["c++", "-O3", *flags, "-DFROOT_RECORD_VERSION=2", HERE / "root_matrix.cxx",
             custom / "ExternalRecord.cxx", "records.cxx", "external.cxx", "vectors.cxx", *libraries, "-lROOTDataFrame",
             "-o", root], cwd=work)
    cargo_flags = ["--locked", "--offline", "--release"]
    target = REPO / "target" / "ttree-matrix"
    command(["cargo", "build", *cargo_flags, "--target-dir", target, "--example", "bench_ttree"], timeout=300)
    software = {"ROOT": root_version, "ROOT_prefix": command(["root-config", "--prefix"]),
                "CXX": command(["c++", "--version"]).splitlines()[0], "ROOT_cflags": flags,
                "ROOT_libraries": libraries, "CXX_optimization": "-O3", "custom_dictionary_version": 2,
                "rustc": command(["rustc", "-vV"]), "Cargo": command(["cargo", "--version"]),
                "Cargo_flags": cargo_flags, "RUSTFLAGS": os.environ.get("RUSTFLAGS"),
                "Python": sys.version, "Python_packages": versions()}
    return {"ROOT": [root], "RDataFrame": [root], "froot": [target / "release/examples/bench_ttree"],
            "uproot": [sys.executable, HERE / "uproot_matrix.py"]}, software


def sources(work, args, root):
    generated = []
    generation = {}
    for name, family, count in (("jagged-startup", "jagged", args.startup),
                                ("jagged-sustained", "jagged", args.sustained),
                                ("mixed", "mixed", args.startup),
                                ("catalog-startup", "catalog", args.startup),
                                ("catalog-growing", "catalog", min(args.sustained, 4096))):
        path = work / f"{name}.root"
        start = time.perf_counter_ns()
        command([*root, "generate", path, count, args.batch, family])
        generation[name] = {"generator": "root_matrix.cxx", "objects" if family == "catalog" else "entries": count,
                            "generation_ns": time.perf_counter_ns() - start}
        generated.append(Source(name, family, path, "ids", uproot=family in ("jagged", "catalog"), write=True))
    generated.append(Source("metadata-list", "metadata", work / "mixed.root", "ids"))
    pinned = [
        Source("physics-unsplit", "physics", FIXTURES / "physics_events/events.root", "p4", args.repeats, write=True),
        Source("physics-split", "physics", FIXTURES / "physics_split/events.root", "p4.", args.repeats, uproot=True),
        Source("physics-vector", "vectors", FIXTURES / "ttree_lorentz_vectors/producer.root", "p4_zero", args.repeats, write=True),
        Source("clones-dense", "clones", FIXTURES / "clones_dense/dense.root", "p4s", args.repeats),
        Source("clones-memberwise", "clones", FIXTURES / "clones_memberwise/events.root", "p4s", args.repeats),
        Source("clones-split", "clones", FIXTURES / "clones_split/events.root", "p4s", args.repeats),
        Source("clones-sparse", "clones", FIXTURES / "clones_sparse/sparse.root", "p4s", args.repeats, write=True),
        Source("automatic", "automatic", FIXTURES / "conventional_records/records.root", "record", args.repeats, write=True),
        Source("custom-v1", "custom1", FIXTURES / "custom_streamers/version-1.root", "record", args.repeats),
        Source("custom-v2", "custom2", FIXTURES / "custom_streamers/version-2.root", "record", args.repeats, write=True),
    ]
    return generated + pinned, generation


def read_args(workers, engine, source, mode, batch, threads=1, passes=None):
    operation = "rdf" if engine == "RDataFrame" else "read"
    if mode == "counter":
        batch *= 4
    return [*workers[engine], operation, *source.args(), mode,
            source.passes if passes is None else passes, batch, threads]


def identity(result):
    if not isinstance(result, dict) or any(type(result.get(key)) is not int or result[key] < 0 for key in RESULT):
        raise ValueError("worker omitted a nonnegative integer result field")
    return {key: result[key] for key in RESULT}


def measurement(raw):
    result = json.loads(raw)
    identity(result)
    if any(type(result.get(key)) is not int or result[key] <= 0 for key in ("elapsed_ns", "rss_kib")):
        raise ValueError("worker omitted positive elapsed time or RSS")
    return result


def string_words(text):
    data = text.encode("ascii")
    return [(len(data), 0), *((byte, 1) for byte in data)]


def generated_result(family, size, mode, passes):
    """Independently derive the generated data from the producer formulas."""
    result = dict.fromkeys(RESULT, 0)

    def add(index, values):
        digest = index + 1
        for value, width in values:
            digest = ((digest * 1_000_003) ^ (value + width)) & MASK
            result["words"] += 1
            result["logical_bytes"] += width
        result["rows"] += 1
        result["digest"] = (result["digest"] + digest) & MASK

    if family == "catalog":
        objects = sorted((f"note-{i // 2}", i % 2 + 1, f"Run metadata item {i}") for i in range(size))
        for iteration in range(passes):
            for index, (key, cycle, value) in enumerate(objects):
                add(iteration * size + index, [*string_words(key), (cycle, 4), *string_words(value)])
        return result

    for iteration in range(passes):
        offset = iteration * (size + (mode != "counter"))
        for index in range(size):
            count = (index * 17 + index // 11) % 8
            if mode == "filter" and count < 2:
                continue
            values = [(count, 4)]
            if mode != "counter":
                values.extend((((index * 73 + slot * 37) % 8192 - 4096) & 0xFFFFFFFF, 4)
                              for slot in range(count))
            if mode in ("full", "owned"):
                values.extend((((index + slot * 7) % 31 - 15) & 0xFFFFFFFF, 4) for slot in range(count))
            add(0 if mode in ("counter", "filter") else offset + index, values)
        if family == "mixed":
            add(offset + size, [(1, 0), *string_words("run metadata"), *string_words("dataset"),
                                *string_words("mixed events")])
    return result


def baseline(workers, source, mode, batch, env, generated, passes=None):
    expected = identity(json.loads(command(read_args(workers, "ROOT", source, mode, batch, passes=passes), env=env)))
    if generated:
        size = generated.get("entries", generated.get("objects"))
        analytic = generated_result(source.family, size, mode, passes if passes is not None else source.passes)
        if analytic != expected:
            raise ValueError(f"generated ROOT source differs from analytic values: {expected} != {analytic}")
    return expected


def rotated(engines, trial):
    shift = trial % len(engines)
    return engines[shift:] + engines[:shift]


def failure(error):
    if isinstance(error, subprocess.CalledProcessError):
        return (error.stderr or error.stdout or str(error)).strip()[-4000:]
    return str(error)


def trials(work, args, workers, env, source, mode, engines, expected, *, output_codec=None):
    results = []
    for trial in range(args.trials):
        for position, engine in enumerate(rotated(engines, trial)):
            engine, threads = engine
            sample = {"trial": trial + 1, "position": position + 1, "engine": engine, "threads": threads}
            path = work / f"output-{source.name}-{mode}-{engine}-{trial}.root"
            try:
                sample["warm_attempt_ns"] = warm(source.path)
                if output_codec is None:
                    raw = command(read_args(workers, engine, source, mode, args.batch, threads), env=env)
                    reading = measurement(raw)
                    if engine == "RDataFrame" and reading.get("worker_slots") != threads:
                        raise ValueError("RDataFrame did not establish the requested slot count")
                    sample["measurement"] = reading
                    actual = identity(reading)
                else:
                    raw = command([*workers[engine], "write", *source.args(), path, output_codec, args.batch], env=env)
                    sample["measurement"] = measurement(raw)
                    result_source = Source(source.name, source.family, path, source.branch, tree=source.tree)
                    verify = [*workers["ROOT"], "verify", *result_source.args(), output_codec, source.path]
                    checked = json.loads(command(verify, env=env))
                    sample["output"] = {"file": fingerprint(path), "ROOT_verification": checked}
                    actual = identity(checked)
                    if sample["measurement"]["rows"] != actual["rows"] - (source.family == "mixed"):
                        raise ValueError("writer receipt does not match the reopened file")
                if actual != expected:
                    raise ValueError(f"observed {actual} differs from independent ROOT result {expected}")
                sample["status"] = "qualified"
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                sample.update(status="failed", reason=failure(error))
            finally:
                path.unlink(missing_ok=True)
            results.append(sample)
    summary = {}
    for engine, threads in engines:
        times = [sample["measurement"]["elapsed_ns"] for sample in results
                 if sample["engine"] == engine and sample["threads"] == threads and sample["status"] == "qualified"]
        if times:
            summary[f"{engine}/{threads}"] = {"elapsed_ns": spread(times),
                                               "operations_per_second": spread([expected["rows"] * 1e9 / t for t in times]),
                                               "logical_MB_per_second": spread([expected["logical_bytes"] * 1000 / t for t in times])}
    return {"expected": expected, "samples": results, "summary": summary}


def run(work, args):
    print("Building ROOT and froot workload runners", flush=True)
    workers, software = build(work)
    fixtures, generation = sources(work, args, workers["ROOT"])
    env = {**os.environ, "OPENBLAS_NUM_THREADS": "1", "OMP_NUM_THREADS": "1", "MKL_NUM_THREADS": "1"}
    report = {
        "captured_at_utc": datetime.now(timezone.utc).isoformat(),
        "qualification": "shared runner, informative, without release thresholds",
        "froot_revision": command(["git", "rev-parse", "HEAD"]), "software": software,
        "environment": environment(work), "profiles": {}, "baseline_failures": [],
        "harness": {str(path.relative_to(REPO)): fingerprint(path) for path in
                    [HERE / "matrix.py", HERE / "root_matrix.cxx", HERE / "uproot_matrix.py",
                     REPO / "examples/bench_ttree.rs", REPO / "Cargo.lock", REPO / "flake.lock",
                     FIXTURES / "conventional_records/Records.h", FIXTURES / "custom_streamers/ExternalRecord.cxx"]},
        "settings": {"trials": args.trials, "batch_entries": args.batch, "generated_entries": [args.startup, args.sustained],
                     "pinned_fixture_passes_per_trial": args.repeats, "owner_budget_bytes": 64 * 1024 * 1024,
                     "selected_profiles": args.profiles,
                     "parallel_in_flight_bytes": 4 * 1024 * 1024, "zlib_level": 4,
                     "cache": "fresh workers and whole-file warm-read attempt; direct TTree read cache and uproot object/array caches disabled; RDF internal defaults",
                     "read_interval": "file open through consumption, without launch, imports or fixture generation",
                     "write_interval": "source open and decode through destination finalization, sync and close; source teardown excluded",
                     "counter_batch_entries": 4 * args.batch,
                     "owned": "copied canonical row values, then consumed inside the interval",
                     "owned_bytes": "logical widths of copied values, without per-language object overhead",
                     "logical_bytes": "selected numeric/byte payload widths, without synthetic shape markers",
                     "rss": "fresh-process Linux VmHWM in KiB, measured after the operation"},
    }
    if args.profiles:
        selected = set(args.profiles)
        unknown = selected - {source.name for source in fixtures}
        if unknown:
            raise ValueError(f"unknown profiles: {sorted(unknown)}")
        fixtures = [source for source in fixtures if source.name in selected]
    for source in fixtures:
        print(f"Measuring {source.name}", flush=True)
        report["profiles"][source.name] = profile = {
            "family": source.family, "tree": source.tree, "branch": source.branch, "passes": source.passes,
            "operation_unit": {"metadata": "UserInfo lists", "catalog": "named-object cycles"}.get(source.family, "events"),
            "selected_values": SELECTIONS[source.family],
            "source": {"hash": fingerprint(source.path), "generation": generation.get(source.name),
                       "path": (str(source.path.relative_to(REPO)) if source.path.is_relative_to(REPO) else source.path.name)},
            "read": {}, "write": {}, "capability_gaps": {}}
        modes = ["full"] if source.family in ("metadata", "catalog") else ["full", "project", "owned"]
        if source.name == "jagged-sustained":
            modes += ["counter", "filter"]
        if not source.uproot:
            profile["capability_gaps"]["uproot/read"] = {
                "mixed": "no matched UserInfo load with the equivalent jagged scan",
                "metadata": "no matched UserInfo traversal for this profile",
                "catalog": "no qualified named-object cycle and directory adapter in this benchmark",
                "clones": "no qualified common TClonesArray slot and hole reader for these transports",
                "custom1": "requires ExternalRecord's handwritten versioned Streamer",
                "custom2": "requires ExternalRecord's handwritten versioned Streamer",
            }.get(source.family, "no equivalent uproot object adapter qualified for this class layout")
        if not source.write:
            profile["capability_gaps"]["write"] = "this source layout is measured for reading; writer profiles use the declared admitted targets"
        elif source.family not in ("jagged", "catalog"):
            profile["capability_gaps"]["uproot/write"] = "no matched TTree object or UserInfo writer for this schema"
        for mode in modes:
            engines = [("froot", 1), ("ROOT", 1)]
            if source.uproot:
                engines.append(("uproot", 1))
            if mode == "counter":
                engines.extend((("froot", 2), ("RDataFrame", 1), ("RDataFrame", 2)))
            if mode == "filter":
                engines.extend((("RDataFrame", 1), ("RDataFrame", 2)))
            try:
                expected = baseline(workers, source, mode, args.batch, env, generation.get(source.name))
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                report["baseline_failures"].append({"profile": source.name, "mode": mode, "reason": failure(error)})
                continue
            profile["read"][mode] = trials(work, args, workers, env, source, mode, engines, expected)
        if source.write:
            try:
                expected = baseline(workers, source, "full", args.batch, env, generation.get(source.name), passes=1)
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                report["baseline_failures"].append({"profile": source.name, "mode": "write", "reason": failure(error)})
                continue
            engines = [("froot", 1), ("ROOT", 1)] + ([("uproot", 1)] if source.family in ("jagged", "catalog") else [])
            for codec in ("raw", "zlib"):
                profile["write"][codec] = trials(work, args, workers, env, source, codec, engines, expected,
                                                  output_codec=codec)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--storage-dir", type=Path)
    parser.add_argument("--trials", type=int, default=3)
    parser.add_argument("--startup", type=int, default=97)
    parser.add_argument("--sustained", type=int, default=24601)
    parser.add_argument("--repeats", type=int, default=64)
    parser.add_argument("--batch", type=int, default=512)
    parser.add_argument("--profiles", nargs="+", help="run only the named profiles for diagnosis")
    args = parser.parse_args()
    if not (0 < args.trials <= 30 and 0 < args.startup < args.sustained <= 1_000_000
            and 0 < args.repeats <= 4096 and 0 < args.batch <= 32768):
        parser.error("choose positive bounded trials, rows, repeats and batch sizes, with startup smaller than sustained")
    with tempfile.TemporaryDirectory(prefix="froot-ttree-matrix-", dir=args.storage_dir) as work:
        result = run(Path(work).resolve(), args)
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    failures = sum(sample["status"] != "qualified" for profile in result["profiles"].values()
                   for phase in ("read", "write") for mode in profile[phase].values()
                   for sample in mode["samples"])
    if failures or result["baseline_failures"]:
        raise SystemExit(f"{failures} failed trials and {len(result['baseline_failures'])} failed baselines; details in {args.output}")


if __name__ == "__main__":
    main()
