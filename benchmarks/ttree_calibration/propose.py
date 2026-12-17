#!/usr/bin/env python3
"""Summarize verified calibration runs and derive review-only candidate limits."""

import argparse
from collections import defaultdict
import hashlib
import json
import lzma
from math import ceil
from pathlib import Path
from statistics import median

MIN_TRIALS = 7
MAD_FRACTION = 0.10
TAIL_FRACTION = 1.50
NEAR_FAST = 1.10
ELAPSED_HEADROOM = 1.25
OWNER_HEADROOM = 1.15
RSS_HEADROOM = 1.20
OWNER_METRICS = ("accounted_peak", "destination_accounted_peak", "accounted_peak_bytes",
                 "destination_accounted_peak_bytes")


def load(path):
    opener = lzma.open if path.suffix == ".xz" else open
    with opener(path, "rt", encoding="utf-8") as stream:
        return json.load(stream)


def spread(values):
    middle = median(values)
    return {"median": middle, "min": min(values), "max": max(values),
            "mad": median(abs(value - middle) for value in values)}


def samples_summary(samples, accepted, rows, logical_bytes, *, owner_metrics=()):
    measurements = []
    failed = []
    trial_ids = set()
    for sample in samples:
        trial = sample["trial"]
        if trial in trial_ids:
            raise ValueError(f"duplicate trial {trial}")
        trial_ids.add(trial)
        if accepted(sample):
            result = sample["measurement"]
            for key in ("elapsed_ns", "rss_kib"):
                if type(result.get(key)) is not int or result[key] <= 0:
                    raise ValueError(f"qualified trial {trial} lacks positive {key}")
            for key in owner_metrics:
                if type(result.get(key)) is not int or result[key] < 0:
                    raise ValueError(f"qualified trial {trial} lacks nonnegative {key}")
            measurements.append(result)
        else:
            failed.append({"trial": trial, "reason": sample.get("reason", sample.get("error", "worker did not qualify"))})
    metrics = {"trials": len(samples), "qualified": len(measurements), "failed": failed}
    if not measurements:
        return {**metrics, "stability": "incomplete"}
    times = [value["elapsed_ns"] for value in measurements]
    timing = spread(times)
    metrics.update(elapsed_ns=timing, operations_per_second=spread([rows * 1e9 / t for t in times]),
                   logical_MB_per_second=spread([logical_bytes * 1000 / t for t in times]),
                   relative_mad=timing["mad"] / timing["median"],
                   max_to_median=timing["max"] / timing["median"])
    for name in ("rss_kib", *OWNER_METRICS, "setup_ns", "finish_ns", "finalization_ns", "sync_and_close_ns"):
        values = [value[name] for value in measurements if value.get(name) is not None]
        if values:
            metrics[name] = spread(values)
            if len(values) != len(measurements):
                raise ValueError(f"some qualified trials omitted otherwise available {name}")
    if "sync_and_close_ns" in metrics:
        slowest = max(measurements, key=lambda item: item["elapsed_ns"])
        metrics["slowest_write_phases_ns"] = {key: slowest[key]
                                               for key in ("elapsed_ns", "finalization_ns", "sync_and_close_ns")}
    if failed or len(measurements) < MIN_TRIALS:
        metrics["stability"] = "incomplete"
    elif metrics["relative_mad"] > MAD_FRACTION or metrics["max_to_median"] > TAIL_FRACTION:
        metrics["stability"] = "unstable"
    else:
        metrics["stability"] = "stable"
    return metrics


def round_up(value, multiple):
    return max(multiple, ceil(value / multiple) * multiple)


def limits(metrics, rows, logical_bytes):
    if metrics["stability"] != "stable":
        return None
    time = round_up(metrics["elapsed_ns"]["median"] * ELAPSED_HEADROOM, 1000)
    result = {"elapsed_median_ns_ceiling": time, "reference_relative_elapsed_ceiling": ELAPSED_HEADROOM,
              "operations_per_second_floor": rows * 1e9 / time,
              "logical_MB_per_second_floor": logical_bytes * 1000 / time,
              "rss_kib_ceiling": round_up(metrics["rss_kib"]["max"] * RSS_HEADROOM, 256)}
    for key in OWNER_METRICS:
        if key in metrics:
            result[key + "_ceiling"] = round_up(metrics[key]["max"] * OWNER_HEADROOM, 65536)
    return result


def groups(samples, keys):
    grouped = defaultdict(list)
    for sample in samples:
        grouped[tuple(sample[key] for key in keys)].append(sample)
    return grouped


def owner_metrics(family, phase):
    if family == "primitives":
        return ("accounted_peak_bytes",)
    if phase == "write":
        return ("accounted_peak", "destination_accounted_peak")
    return ("accounted_peak",)


def reference_rows(extended, primitives, *, provisional=True):
    for family, report in (("extended", extended), ("primitives", primitives)):
        if report is None:
            continue
        for name, profile in report["profiles"].items():
            if family == "extended":
                cases = [(phase, mode, data) for phase in ("read", "write") for mode, data in profile[phase].items()]
            else:
                cases = [(phase, "zlib", {"expected": profile["expected"],
                                          "samples": [s for s in profile["samples"] if s["operation"] == phase]})
                         for phase in ("read", "write")]
            for phase, mode, data in cases:
                if family == "extended":
                    rows = data["expected"]["rows"]
                    size = data["expected"]["logical_bytes"]
                    group_keys = ("engine", "threads")
                    accepted = lambda sample: sample["status"] == "qualified"
                else:
                    rows = data["expected"]["entries"]
                    size = profile["logical_bytes"]
                    group_keys = ("engine",)
                    accepted = lambda sample: sample["valid"]
                for label, samples in groups(data["samples"], group_keys).items():
                    engine = label[0]
                    threads = label[1] if len(label) == 2 else 1
                    required = owner_metrics(family, phase) if engine == "froot" else ()
                    metrics = samples_summary(samples, accepted, rows, size, owner_metrics=required)
                    yield {"suite": family, "profile": name, "phase": phase, "mode": mode,
                           "engine": engine, "threads": threads, "operations": rows, "logical_bytes": size,
                           "measurements": metrics,
                           "candidate_limits": limits(metrics, rows, size) if engine == "froot" and provisional else None}


def tuning_rows(report):
    for name, profile in report["profiles"].items():
        cases = [("read", mode, data) for mode, data in profile["read"].items()]
        cases.append(("write", "full", profile["write"]))
        for phase, mode, data in cases:
            grouped = defaultdict(list)
            for sample in data["samples"]:
                grouped[tuple(sorted(sample["settings"].items()))].append(sample)
            for settings, samples in grouped.items():
                expected = data["expected"]
                metrics = samples_summary(samples, lambda s: s["status"] == "qualified",
                                          expected["rows"], expected["logical_bytes"],
                                          owner_metrics=owner_metrics("extended", phase))
                yield {"profile": name, "phase": phase, "mode": mode, "settings": dict(settings),
                       "measurements": metrics}


def choose(rows, phase, modes):
    eligible = [row for row in rows if row["profile"] == "sustained" and row["phase"] == phase
                and row["measurements"]["stability"] == "stable"]
    grouped = defaultdict(dict)
    for row in eligible:
        settings = dict(row["settings"])
        mode = settings.pop("codec") if phase == "write" else row["mode"]
        if mode in modes:
            grouped[tuple(sorted(settings.items()))][mode] = row["measurements"]
    quickest = {}
    for mode in modes:
        times = [variants[mode]["elapsed_ns"]["median"] for variants in grouped.values() if mode in variants]
        if not times:
            return None
        quickest[mode] = min(times)
    options = []
    for settings, variants in grouped.items():
        if variants.keys() != quickest.keys():
            continue
        slowdown = max(variants[mode]["elapsed_ns"]["median"] / quickest[mode] for mode in modes)
        if slowdown <= NEAR_FAST:
            memory_key = "destination_accounted_peak" if phase == "write" else "accounted_peak"
            memory = max(variants[mode][memory_key]["max"] for mode in modes)
            # Favor the smaller worst owner peak, then the lower setting.
            options.append((memory, settings, slowdown))
    if not options:
        return None
    memory, settings, slowdown = min(options)
    return {"settings": dict(settings), "maximum_accounted_peak_bytes": memory,
            "worst_median_ratio_to_fastest": slowdown}


def fingerprint(path, *, uncompressed=False):
    opener = lzma.open if uncompressed and path.suffix == ".xz" else open
    with opener(path, "rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def comparable(reports):
    first = reports[0]
    reference = first["environment"]
    reference_hashes = first["harness"]
    for report in reports:
        if report["froot_revision"] != first["froot_revision"]:
            raise ValueError("reports measure different froot revisions")
        for field in ("platform", "machine", "cpu_model", "affinity_cpus", "cpu_quota", "memory_limit", "storage_mount"):
            if report["environment"][field] != reference[field]:
                raise ValueError(f"reports differ on {field}")
        hashes = report.get("harness", report.get("sources"))
        for lockfile in ("Cargo.lock", "flake.lock"):
            if hashes[lockfile] != reference_hashes[lockfile]:
                raise ValueError(f"reports differ on {lockfile}")
        for field in ("rustc", "ROOT", "CXX", "CXX_optimization", "ROOT_prefix", "RUSTFLAGS"):
            software = report["software"]
            if software.get(field, software.get(field.lower())) != first["software"][field]:
                raise ValueError(f"reports differ on {field}")


def verify_primitive_retest(reference, retest):
    for field in ("settings", "software", "sources", "runtime_tree_modified"):
        if reference[field] != retest[field]:
            raise ValueError(f"primitive retest differs on {field}")
    if reference["profiles"].keys() != retest["profiles"].keys():
        raise ValueError("primitive retest has different profiles")
    for name, profile in reference["profiles"].items():
        other = retest["profiles"][name]
        if profile["fixture"]["file"] != other["fixture"]["file"] or profile["expected"] != other["expected"]:
            raise ValueError(f"primitive retest has a different fixture for {name}")


def reference_proposals(extended, primitives, investigations):
    keys = ("suite", "profile", "phase", "mode", "engine", "threads")
    inconclusive = groups((row for row in investigations if row["measurements"]["stability"] != "stable"), keys)
    for row in reference_rows(extended, primitives):
        if row["candidate_limits"] is not None and tuple(row[key] for key in keys) in inconclusive:
            row["candidate_limits"] = None
            row["limits_withheld"] = "investigation run also needs a stable result"
        yield row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--extended", type=Path, required=True)
    parser.add_argument("--primitives", type=Path, required=True)
    parser.add_argument("--tuning", type=Path, required=True)
    parser.add_argument("--extended-retest", type=Path)
    parser.add_argument("--primitives-retest", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    paths = {name: getattr(args, name) for name in
             ("extended", "primitives", "tuning", "extended_retest", "primitives_retest") if getattr(args, name)}
    reports = {name: load(path) for name, path in paths.items()}
    comparable(list(reports.values()))
    extended = reports["extended"]
    if extended["baseline_failures"] or extended["settings"]["selected_profiles"] is not None:
        raise ValueError("reference proposals require a complete extended baseline")
    if "extended_retest" in reports:
        recorded = reports["extended_retest"]["initial_report"]["uncompressed_sha256"]
        if recorded != fingerprint(paths["extended"], uncompressed=True):
            raise ValueError("extended retest was captured against a different initial report")
    if "primitives_retest" in reports:
        verify_primitive_retest(reports["primitives"], reports["primitives_retest"])
    tuning = list(tuning_rows(reports["tuning"]))
    read = choose(tuning, "read", ("full", "project"))
    write = choose(tuning, "write", ("raw", "zlib"))
    defaults = {"read_batch": read, "write_basket": write}
    if read is None:
        defaults["read_by_scope"] = {mode: choose(tuning, "read", (mode,)) for mode in ("full", "project")}
    if write is None:
        defaults["write_by_codec"] = {codec: choose(tuning, "write", (codec,)) for codec in ("raw", "zlib")}
    investigations = list(reference_rows(reports.get("extended_retest"), reports.get("primitives_retest"),
                                         provisional=False))
    result = {
        "status": "proposed for review",
        "source_revision": extended["froot_revision"],
        "evidence": {name: {"file": path.name, "sha256": fingerprint(path)} for name, path in paths.items()},
        "method": {"minimum_trials": MIN_TRIALS, "maximum_relative_mad": MAD_FRACTION,
                   "maximum_sample_to_median_ratio": TAIL_FRACTION, "near_fast_ratio": NEAR_FAST,
                   "elapsed_headroom": ELAPSED_HEADROOM, "accounted_headroom": OWNER_HEADROOM,
                   "rss_headroom": RSS_HEADROOM, "eligible_results": "all verified trials; invalid trials retained",
                   "retest": "retain runs separately and withhold limits whenever either run is inconclusive"},
        "default_candidates": defaults,
        "tuning": tuning,
        "reference_profiles": list(reference_proposals(extended, reports["primitives"], investigations)),
        "investigation_profiles": investigations,
    }
    args.output.write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    main()
