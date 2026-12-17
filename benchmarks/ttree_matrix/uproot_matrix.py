#!/usr/bin/env python3
"""Read split primitives and jagged branches, and write jagged TTrees with uproot."""

import json
import os
from pathlib import Path
import struct
import sys
import time

import awkward as ak
import numpy as np
import uproot

MASK = (1 << 64) - 1


class Reduction:
    def __init__(self):
        self.rows = self.words = self.logical_bytes = self.digest = 0

    def add(self, index, words, owned):
        if owned:
            words = list(words)
        digest = index + 1
        for word, width in words:
            self.words += 1
            self.logical_bytes += width
            digest = ((digest * 1_000_003) ^ (word + width)) & MASK
        self.rows += 1
        self.digest = (self.digest + digest) & MASK


def open_file(path):
    return uproot.open(path, handler=uproot.source.file.MemmapSource,
                       object_cache=None, array_cache=None,
                       decompression_executor=uproot.TrivialExecutor(),
                       interpretation_executor=uproot.TrivialExecutor())


def output(start, reduction, fetched):
    elapsed = time.perf_counter_ns() - start
    status = Path("/proc/self/status").read_text().splitlines()
    rss = next(int(line.split()[1]) for line in status if line.startswith("VmHWM:"))
    print(json.dumps({**vars(reduction), "elapsed_ns": elapsed, "rss_kib": rss,
                      "accounted_peak": None, "source_requested_bytes": fetched}))


def int_words(count, *values):
    yield int(count) & 0xFFFFFFFF, 4
    for items in values:
        for value in items:
            yield int(value) & 0xFFFFFFFF, 4


def doubles(row):
    for value in row:
        yield struct.unpack("<Q", struct.pack("<d", value))[0], 8


def string_words(value):
    data = value.encode("ascii")
    yield len(data), 0
    for byte in data:
        yield byte, 1


def catalog_keys(directory):
    return sorted((name, int(cycle)) for key in directory.keys(recursive=False, cycle=True)
                  for name, cycle in [key.rsplit(";", 1)])


def catalog_value(directory, name, cycle):
    value = directory[f"{name};{cycle}"]
    if value.classname != "TObjString":
        raise ValueError(f"unexpected catalog class {value.classname}")
    return str(value)


def read_catalog(directory, passes):
    result = Reduction()
    for iteration in range(passes):
        keys = catalog_keys(directory)
        for index, (name, cycle) in enumerate(keys):
            value = catalog_value(directory, name, cycle)
            result.add(iteration * len(keys) + index,
                       (*string_words(name), (cycle, 4), *string_words(value)), False)
    return result


def read_jagged(tree, mode, passes, batch):
    result = Reduction()
    names = {
        "counter": ["n"], "project": ["n", "ids"], "filter": ["n", "ids"],
        "full": ["n", "ids", "flags"], "owned": ["n", "ids", "flags"],
    }[mode]
    for iteration in range(passes):
        index = iteration * (tree.num_entries + (mode != "counter"))
        for arrays in tree.iterate(names, step_size=batch, library="ak", how=dict):
            counts = ak.to_numpy(arrays["n"])
            columns = []
            # Work directly with the offset and value buffers in the borrowed
            # case. Row ownership is added explicitly in Reduction.add.
            for name in names[1:]:
                layout = ak.to_layout(arrays[name])
                columns.append((np.asarray(layout.offsets), ak.to_numpy(layout.content)))
            for row, count in enumerate(counts):
                if mode != "filter" or count >= 2:
                    values = [contents[offsets[row]:offsets[row + 1]] for offsets, contents in columns]
                    result.add(0 if mode in ("counter", "filter") else index,
                               int_words(count, *values), mode == "owned")
                index += 1
    return result


def read_split(tree, mode, passes, batch):
    result = Reduction()
    names = ["p4.fE"] if mode == "project" else ["p4.fE", "p4.fP.fX", "p4.fP.fY", "p4.fP.fZ"]
    for iteration in range(passes):
        index = iteration * tree.num_entries
        # Use the explicitly split primitive leaves, with matched projection.
        for start in range(0, tree.num_entries, batch):
            arrays = [tree[name].array(entry_start=start, entry_stop=min(start + batch, tree.num_entries),
                                      library="np") for name in names]
            for row in zip(*arrays):
                result.add(index, doubles(row), mode == "owned")
                index += 1
    return result


def read(family, source, name, mode, passes, batch):
    start = time.perf_counter_ns()
    with open_file(source) as file:
        if family == "jagged":
            result = read_jagged(file[name], mode, passes, batch)
        elif family == "physics":
            result = read_split(file[name], mode, passes, batch)
        elif family == "catalog":
            result = read_catalog(file["run"], passes)
        else:
            raise ValueError(f"no qualified uproot reader for {family}")
        output(start, result, file.file.source.num_requested_bytes)


def write(source, name, destination, codec, batch):
    start = time.perf_counter_ns()
    compression = uproot.ZLIB(4) if codec == "zlib" else None
    with open_file(source) as input_file:
        source_tree = input_file[name]
        with uproot.create(destination, compression=compression) as out:
            tree = out.mktree(name, {"values": "var * {ids: int32, flags: int32}"},
                              counter_name=lambda _: "n", field_name=lambda _, inner: inner)
            for columns in source_tree.iterate(["n", "ids", "flags"], step_size=batch, library="ak", how=dict):
                for field in ("ids", "flags"):
                    if not bool(ak.all(ak.num(columns[field]) == columns["n"])):
                        raise ValueError("jagged arrays do not match their source counter")
                tree.extend({"values": ak.zip({"ids": columns["ids"], "flags": columns["flags"]})})
            count = tree.num_entries
        report_write(start, destination, count, input_file.file.source.num_requested_bytes)


def write_catalog(source, destination, codec):
    start = time.perf_counter_ns()
    compression = uproot.ZLIB(4) if codec == "zlib" else None
    with open_file(source) as input_file:
        source_directory = input_file["run"]
        keys = catalog_keys(source_directory)
        with uproot.create(destination, compression=compression) as output_file:
            target_directory = output_file.mkdir("run")
            for name, cycle in keys:
                value = catalog_value(source_directory, name, cycle)
                target_directory[name] = uproot.writing.identify.to_TObjString(value)
        report_write(start, destination, len(keys), input_file.file.source.num_requested_bytes)


def report_write(start, destination, rows, fetched):
    with open(destination, "rb") as file:
        os.fsync(file.fileno())
    result = Reduction()
    result.rows = rows
    output(start, result, fetched)


def main():
    operation, family, source, name, _, *args = sys.argv[1:]
    if operation == "read":
        mode, passes, batch, _ = args
        read(family, source, name, mode, int(passes), int(batch))
    elif operation == "write" and family == "jagged":
        destination, codec, batch = args
        write(source, name, destination, codec, int(batch))
    elif operation == "write" and family == "catalog":
        destination, codec, _ = args
        write_catalog(source, destination, codec)
    else:
        raise ValueError("no qualified uproot workload for this operation")


if __name__ == "__main__":
    main()
