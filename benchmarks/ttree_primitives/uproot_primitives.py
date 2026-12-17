"""Fresh-process uproot comparator for a projected i32 TTree."""

from importlib.metadata import version
import json
import os
import sys
import time

import numpy as np
import uproot


def proc_fields(path):
    with open(path, encoding="ascii") as source:
        return dict(line.split(":", 1) for line in source if ":" in line)


def storage():
    return {name: int(value) for name, value in proc_fields("/proc/self/io").items()
            if name in ("read_bytes", "write_bytes")}


def consume(reduction, values):
    if values.dtype != np.dtype(np.int32):
        raise ValueError("expected native signed i32 values")
    start = reduction["entries"] + 1
    weights = np.arange(start, start + len(values), dtype=np.int64)
    reduction["entries"] += len(values)
    reduction["sum"] += int(values.sum(dtype=np.int64))
    reduction["weighted_sum"] += int(weights @ values)


def read(path, entries, batch):
    reduction = {"entries": 0, "sum": 0, "weighted_sum": 0}
    executor = uproot.TrivialExecutor()
    before = storage()
    start = time.perf_counter_ns()
    first_batch = None
    with uproot.open(path, handler=uproot.source.file.MemmapSource,
                     object_cache=None, array_cache=None, num_workers=1,
                     num_fallback_workers=1, decompression_executor=executor,
                     interpretation_executor=executor) as file:
        tree = file["events"]
        if tree.classname != "TTree" or tree.num_entries != entries:
            raise ValueError("wrong TTree or entry count")
        setup = time.perf_counter_ns() - start
        for arrays in tree.iterate(["value"], entry_start=0, entry_stop=entries, step_size=batch,
                                   library="np", decompression_executor=executor,
                                   interpretation_executor=executor):
            consume(reduction, arrays["value"])
            if first_batch is None:
                first_batch = time.perf_counter_ns() - start
        elapsed = time.perf_counter_ns() - start
        source = file.file.source
        requests = source.num_requests
        requested = source.num_requested_bytes
        handler = type(source).__name__
        after = storage()
    return {"elapsed_ns": elapsed, "setup_ns": setup, "first_batch_ns": first_batch,
            "finish_ns": None, "input_preparation_ns": None, "reduction": reduction,
            "source_requests": requests, "source_requested_bytes": requested,
            "source_handler": handler}, before, after


def write(path, entries, batch, level):
    prepare = time.perf_counter_ns()
    values = (np.arange(entries, dtype=np.int32) * 73 + 19) % 8192 - 4096
    reduction = {"entries": 0, "sum": 0, "weighted_sum": 0}
    consume(reduction, values)
    preparation_ns = time.perf_counter_ns() - prepare
    before = storage()
    start = time.perf_counter_ns()
    with uproot.create(path, compression=uproot.ZLIB(level)) as file:
        tree = file.mktree("events", {"value": "int32"}, initial_basket_capacity=10, resize_factor=10)
        setup = time.perf_counter_ns() - start
        for first in range(0, entries, batch):
            tree.extend({"value": values[first:first + batch]})
        finish = time.perf_counter_ns()
    fd = os.open(path, os.O_RDWR)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)
    end = time.perf_counter_ns()
    after = storage()
    return {"elapsed_ns": end - start, "setup_ns": setup, "first_batch_ns": None,
            "finish_ns": end - finish, "input_preparation_ns": preparation_ns, "reduction": reduction,
            "source_requests": None, "source_requested_bytes": None}, before, after


def main():
    if version("uproot") != "5.7.7":
        raise ValueError("expected uproot 5.7.7")
    if sys.argv[1:] == ["versions"]:
        packages = ("uproot", "numpy", "awkward", "awkward-cpp", "cramjam", "fsspec", "packaging", "xxhash")
        print(json.dumps({"runtime": sys.version, **{name: version(name) for name in packages}}))
        return
    operation, path, entries, batch, level = sys.argv[1:]
    if operation == "read":
        result, before, after = read(path, int(entries), int(batch))
    elif operation == "write":
        result, before, after = write(path, int(entries), int(batch), int(level))
    else:
        raise ValueError("expected read or write")
    result.update({"accounted_peak_bytes": None, "source_fetched_bytes": None,
                   "storage_read_bytes": after["read_bytes"] - before["read_bytes"],
                   "storage_write_bytes": after["write_bytes"] - before["write_bytes"],
                   "rss_kib": int(proc_fields("/proc/self/status")["VmHWM"].split()[0])})
    print(json.dumps(result))


if __name__ == "__main__":
    main()
