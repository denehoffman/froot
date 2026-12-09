#!/usr/bin/env python3
"""Scan and copy the native RNTuple profile with pinned uproot and Awkward."""

import json
import os
from pathlib import Path
import sys
import time

import awkward as ak
import uproot

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ttree_matrix"))
from uproot_matrix import Reduction, open_file


def words(identifier, hits):
    yield int(identifier) & 0xffffffff, 4
    if hits is not None:
        yield len(hits), 8
        for pair in hits:
            yield int(pair[0]) & 0xffffffff, 4
            yield int(pair[1]) & 0xffffffff, 4


def scan(events, batch, project, output=None):
    selected = ["id"] if project else ["id", "hits"]
    result = Reduction()
    for chunk in events.iterate(filter_name=selected, step_size=batch, library="ak"):
        ids = ak.to_numpy(chunk["id"])
        if project:
            for identifier in ids:
                result.add(result.rows, words(identifier, None), False)
        else:
            counts = ak.to_numpy(ak.num(chunk["hits"], axis=1))
            pairs = ak.to_numpy(ak.flatten(chunk["hits"], axis=1))
            start = 0
            for identifier, count in zip(ids, counts, strict=True):
                end = start + count
                result.add(result.rows, words(identifier, pairs[start:end]), False)
                start = end
            if start != len(pairs):
                raise ValueError("hit coordinates do not consume the batch")
        if output is not None:
            output.extend(chunk)
    if result.rows != events.num_entries:
        raise ValueError("scan did not consume the complete entry range")
    return {"entries": result.rows, "words": result.words, "logical_bytes": result.logical_bytes,
            "digest": result.digest}


def proc(path, key):
    return next(int(line.split()[1]) for line in Path(path).read_text().splitlines() if line.startswith(key))


def measure(mode, path, batch, destination):
    read = proc("/proc/self/io", "read_bytes:")
    written = proc("/proc/self/io", "write_bytes:")
    start = time.perf_counter_ns()
    finish = None
    with open_file(path) as source:
        events = source["events"]
        if mode == "write":
            with uproot.create(destination, compression=uproot.ZLIB(4)) as output:
                form = events.arrays(filter_name=["id", "hits"], entry_stop=0, library="ak").layout.form
                target = output.mkrntuple("events", form)
                reduction = scan(events, batch, False, target)
                sealing = time.perf_counter_ns()
            with Path(destination).open("rb") as file:
                os.fsync(file.fileno())
            finish = time.perf_counter_ns() - sealing
        else:
            reduction = scan(events, batch, mode == "project")
        elapsed = time.perf_counter_ns() - start
        counters = source.file.source
        print(json.dumps({
            "elapsed_ns": elapsed, "finish_ns": finish, "reduction": reduction,
            "rss_kib": proc("/proc/self/status", "VmHWM:"),
            "storage_read_bytes": proc("/proc/self/io", "read_bytes:") - read,
            "storage_written_bytes": proc("/proc/self/io", "write_bytes:") - written,
            "source_requests": counters.num_requests, "source_requested_bytes": counters.num_requested_bytes,
            "source_fetched_bytes": None, "accounted_peak_bytes": None,
        }))


if __name__ == "__main__":
    _, mode, family, path, batch, *destination = sys.argv
    if family != "native" or mode not in ("full", "project", "write") or len(destination) != (mode == "write"):
        raise SystemExit("unsupported uproot measurement")
    measure(mode, path, int(batch), destination[0] if destination else None)
