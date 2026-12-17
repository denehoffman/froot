#!/usr/bin/env python3
"""Summarize RNTuple calibration and check a TTree replay against the proposal."""

import argparse
import json
from pathlib import Path
import sys

TTREE = Path(__file__).resolve().parents[1] / "ttree_calibration"
sys.path.insert(0, str(TTREE))
from propose import OWNER_METRICS, fingerprint, groups, limits, load, reference_rows, samples_summary

PROFILES = {f"{family}-{size}" for family in ("native", "streamed", "attributes")
            for size in ("startup", "sustained")}
CASE = ("suite", "profile", "phase", "mode", "engine", "threads")


def modern_rows(report):
    for profile in sorted(PROFILES | report["profiles"].keys()):
        entry = report["profiles"].get(profile, {})
        if "operations" not in entry:
            yield {"profile": profile, "error": entry.get("error", "profile missing")}
            continue
        for operation in ("full", "project", "write"):
            data = entry["operations"][operation]
            required = {"froot", "ROOT"}
            if profile.startswith("native-"):
                required.update(("uproot", "RDataFrame"))
            expected = data["expected"]
            rows, size = expected["entries"], expected["logical_bytes"]
            engines = groups(data["samples"], ("engine",))
            for engine in sorted(required | {key[0] for key in engines}):
                samples = engines.get((engine,), ())
                owners = ()
                if engine == "froot":
                    owners = ("accounted_peak_bytes",)
                    if operation == "write":
                        owners += ("destination_accounted_peak_bytes",)
                metrics = samples_summary(samples, lambda sample: sample["valid"], rows, size, owner_metrics=owners)
                record = {"profile": profile, "operation": operation, "engine": engine, "measurements": metrics,
                          "candidate_limits": limits(metrics, rows, size) if engine == "froot" else None}
                if operation == "write" and samples and "finish_ns" in metrics:
                    slowest = max((sample["measurement"] for sample in samples if sample["valid"]),
                                  key=lambda measurement: measurement["elapsed_ns"])
                    record["slowest_write_ns"] = {key: slowest[key] for key in ("elapsed_ns", "finish_ns")}
                yield record


def workloads(report, suite):
    """Capture inputs and reductions while ignoring ephemeral paths and generation timing."""
    if suite == "primitives":
        return {name: (p["fixture"]["file"], p["expected"], p["logical_bytes"])
                for name, p in report["profiles"].items()}
    return {name: (p["source"]["hash"], p["selected_values"], p["passes"],
                   {phase: {mode: data["expected"] for mode, data in p[phase].items()} for phase in ("read", "write")})
            for name, p in report["profiles"].items()}


def evidence_differences(reference, current, suite):
    differences = [key for key in ("settings", "environment") if reference[key] != current[key]]
    software = []
    for report in (reference, current):
        recorded = report["software"].copy()
        if "froot_dependencies" in recorded:
            package, newline, graph = recorded["froot_dependencies"].partition("\n")
            name, separator, _checkout_path = package.rpartition(" (")
            if separator and package.endswith(")"):
                recorded["froot_dependencies"] = name + newline + graph
        software.append(recorded)
    if software[0] != software[1]:
        differences.append("software")
    harness_key = "sources" if suite == "primitives" else "harness"
    for path in reference[harness_key].keys() | current[harness_key].keys():
        if reference[harness_key].get(path) != current[harness_key].get(path):
            differences.append(path)
    original, replay = workloads(reference, suite), workloads(current, suite)
    differences.extend(f"workload {name}" for name in original.keys() | replay.keys()
                       if original.get(name) != replay.get(name))
    if current.get("baseline_failures") or current.get("runtime_tree_modified"):
        differences.append("replay failed qualification or has uncommitted runtime changes")
    return sorted(differences)


def candidate_check(reference, current):
    if not current or current["measurements"]["stability"] != "stable":
        return "replay inconclusive", []
    bounds = reference["candidate_limits"]
    if bounds is None:
        return "reference candidate unavailable", []
    metrics = current["measurements"]
    wall = metrics["elapsed_ns"]["median"]
    base = reference["measurements"]["elapsed_ns"]["median"]
    checks = {
        "elapsed_median_ns": wall <= bounds["elapsed_median_ns_ceiling"],
        "relative_elapsed": wall <= base * bounds["reference_relative_elapsed_ceiling"],
        "operations_per_second": metrics["operations_per_second"]["median"] >= bounds["operations_per_second_floor"],
        "logical_MB_per_second": metrics["logical_MB_per_second"]["median"] >= bounds["logical_MB_per_second_floor"],
        "rss_kib": metrics["rss_kib"]["max"] <= bounds["rss_kib_ceiling"],
    }
    for key in OWNER_METRICS:
        if key + "_ceiling" in bounds:
            checks[key] = key in metrics and metrics[key]["max"] <= bounds[key + "_ceiling"]
    exceeded = [key for key, ok in checks.items() if not ok]
    return ("outside candidate" if exceeded else "within candidate"), exceeded


def ttree_check(proposal, references, current):
    rows = {tuple(row[key] for key in CASE): row
            for row in reference_rows(current["extended"], current["primitives"], provisional=False)}
    differences = {suite: evidence_differences(references[suite], current[suite], suite) for suite in references}
    results = []
    for reference in proposal["reference_profiles"]:
        if reference["engine"] != "froot":
            continue
        actual = rows.pop(tuple(reference[key] for key in CASE), None)
        status, exceeded = candidate_check(reference, actual)
        comparable = not differences[reference["suite"]]
        results.append({**{key: reference[key] for key in CASE}, "comparable": comparable,
                        "candidate_diagnostic": status, "exceeded": exceeded,
                        "measurements": actual["measurements"] if actual else None})
    return {"reference_revision": proposal["source_revision"], "reference_status": proposal["status"],
            "replay_revisions": {suite: report["froot_revision"] for suite, report in current.items()},
            "comparison_differences": differences, "profiles": results,
            "unexpected_froot_profiles": [key for key in rows if key[4] == "froot"]}


def modern_check(report, replay):
    rows = list(modern_rows(report))
    replay_rows = list(modern_rows(replay))
    differences = [key for key in ("froot_revision", "runtime_tree_modified", "software", "sources",
                                   "settings", "environment") if report[key] != replay[key]]
    differing_source_hashes = {}
    for profile in sorted(report["profiles"].keys() | replay["profiles"].keys()):
        first = report["profiles"].get(profile, {})
        second = replay["profiles"].get(profile, {})
        original, repeated = first.get("source", {}), second.get("source", {})
        source_a, source_b = original.get("file", {}), repeated.get("file", {})
        if source_a != source_b:
            differing_source_hashes[profile] = {"initial": source_a, "retest": source_b}
        values_a, values_b = ({op: case["expected"] for op, case in p.get("operations", {}).items()}
                              for p in (first, second))
        oracle = original.get("ROOT_verification", {})
        if (not source_a or source_a.get("size_bytes") != source_b.get("size_bytes")
                or oracle.get("finalized") is not True or oracle != repeated.get("ROOT_verification")
                or not values_a or values_a != values_b):
            differences.append(f"workload {profile}")
    by_workload = {(row["profile"], row.get("operation"), row.get("engine")): row for row in replay_rows}
    for row in rows:
        key = (row["profile"], row.get("operation"), row.get("engine"))
        if row.get("candidate_limits") is not None:
            status, exceeded = candidate_check(row, by_workload.get(key))
            row["retest_diagnostic"] = {"status": status, "exceeded": exceeded}
            if differences or status != "within candidate":
                row["candidate_limits"] = None
                row["limits_withheld"] = "replay must be comparable, stable, and within the candidate"
    for row in replay_rows:
        row.pop("candidate_limits", None)
    return {"revision": report["froot_revision"], "measured_settings": report["settings"],
            "retest_differences": differences, "regenerated_source_hashes": differing_source_hashes,
            "profiles": rows, "retest_profiles": replay_rows}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("rntuple", "rntuple-retest", "primitives", "extended", "output"):
        parser.add_argument("--" + name, required=True, type=Path)
    parser.add_argument("--ttree-proposal", default=TTREE / "proposal.json", type=Path,
                        help="reference proposal with its archives in a sibling evidence directory")
    args = parser.parse_args()
    proposal = load(args.ttree_proposal)
    references = {}
    for suite in ("primitives", "extended"):
        evidence = proposal["evidence"][suite]
        path = args.ttree_proposal.parent / "evidence" / evidence["file"]
        if fingerprint(path) != evidence["sha256"]:
            raise ValueError(f"{suite} reference hash differs from the proposal")
        references[suite] = load(path)
        if references[suite]["froot_revision"] != proposal["source_revision"]:
            raise ValueError(f"{suite} reference revision differs from the proposal")
    paths = {name: getattr(args, name) for name in ("rntuple", "rntuple_retest", "primitives", "extended")}
    reports = {name: load(path) for name, path in paths.items()}
    modern = reports.pop("rntuple")
    retest = reports.pop("rntuple_retest")
    result = {
        "status": "diagnostic only",
        "method": proposal["method"],
        "evidence": {name: {"file": path.name, "sha256": fingerprint(path)} for name, path in paths.items()},
        "rntuple": modern_check(modern, retest),
        "ttree": ttree_check(proposal, references, reports),
    }
    args.output.write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    main()
