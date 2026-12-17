#!/usr/bin/env python3
"""Compare complete in-memory writes with a local C++ ROOT installation."""

import csv
import io
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
SETTINGS = {"raw": 0, "zlib": 104, "zlib-1": 101, "zlib-9": 109, "lz4": 401, "zstd-5": 505}


def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def main():
    samples = int(os.environ.get("FROOT_SAMPLES", 7))
    if samples <= 0 or samples % 2 == 0:
        sys.exit("FROOT_SAMPLES must be odd and positive")
    with tempfile.TemporaryDirectory(prefix="froot-write-") as temporary:
        base = Path(temporary)
        exe = base / ("root_write.exe" if os.name == "nt" else "root_write")
        version = config("--version")
        subprocess.run([*shlex.split(os.environ.get("CXX", "c++")),
                        *shlex.split(config("--cflags")), "-O3", "-DNDEBUG",
                        str(HERE / "root_write.cxx"), "-o", exe, *shlex.split(config("--libs"))],
                       check=True)
        files = base / "inputs"
        report = subprocess.check_output(
            ["cargo", "bench", "--locked", "--bench", "write"], cwd=HERE.parents[1],
            env={**os.environ, "FROOT_BENCH_OUTPUT": str(files), "FROOT_SAMPLES": str(samples)},
            text=True,
        )
        # ROOT fills individual entries. Only compare the full-column cases,
        # without the cancellation or repeated append variants.
        cases = {}
        requests = []
        rows = list(csv.DictReader(io.StringIO(report)))
        full = max(int(row["append_entries"]) for row in rows)
        for row in rows:
            dataset, codec = row["dataset"], row["codec"]
            unit, entries = row["unit_entries"], row["append_entries"]
            if dataset == "ScalarTreeWithToken" or int(entries) != full:
                continue
            name = f"{dataset}-{codec}-{unit}-{entries}.root"
            if (files / name).stat().st_size != int(row["file_bytes"]):
                sys.exit(f"Incorrect froot warm-up length for {name}")
            cases[name] = row
            requests.append(f"{name} {dataset} {SETTINGS[codec]} {unit} {entries} {samples}\n")
        result = subprocess.run([exe], cwd=files, check=True, text=True,
                                input="".join(requests), stdout=subprocess.PIPE)
        root = {name: (us, size) for name, us, size in csv.reader(io.StringIO(result.stdout))}
        if not cases or root.keys() != cases.keys():
            sys.exit("ROOT and froot case lists differ")
        out = csv.writer(sys.stdout, lineterminator="\n")
        out.writerow(["input", "root_version", "dataset", "codec", "unit_entries", "entries",
                      "froot_us", "root_us", "root_over_froot", "froot_bytes", "root_bytes"])
        for name, row in cases.items():
            us, size = root[name]
            ratio = float(us) / float(row["median_us"])
            out.writerow([os.environ.get("FROOT_INPUT", "cyclic"), version, row["dataset"],
                          row["codec"], row["unit_entries"], row["append_entries"],
                          row["median_us"], us, f"{ratio:.2f}", row["file_bytes"], size])


if __name__ == "__main__":
    main()
