# Equivalent primitive TTree benchmarks

The startup profile uses 4,096 entries. The sustained profile uses 1,048,593
entries, including a final partial basket. Pinned ROOT generates an ordinary
TTree with `value` and `unused` i32 branches. Each reader selects `value`
over the complete entry range. Each writer creates a TTree with that same
`value` branch from prepared native i32 input. The common reduction counts
values and computes their signed sum and their sum weighted by the one-based
entry number.

The files use zlib level 4 and a target of 16,384 entries per basket. The
froot and uproot read batches also use that entry target. ROOT bulk reads the
selected branch basket-by-basket with its read cache disabled. uproot uses
its local memory-mapped source, synchronous executors, and disabled object and
array caches. [ROOT bulk branch reader](https://root.cern.ch/doc/v640/classTBranch.html),
[uproot 5.7.7 source counters](https://github.com/scikit-hep/uproot5/blob/v5.7.7/src/uproot/source/chunk.py).

Read timing spans file open through the final reduction. The setup and
first-batch samples explain startup costs within that interval. Write timing
spans destination creation through finalization, file synchronization, and
close. Input construction and reduction run before the write timer and have
their own measurement. ROOT uses its ordinary write and close synchronization,
froot uses an explicit sync capability with an opening probe and final sync,
and uproot uses `mktree` and explicitly syncs the closed file. Each trial uses a
fresh output path and measures the file-sync completion level.
[ROOT write and close implementation](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TFile.cxx),
[uproot 5.7.7 TTree writer](https://github.com/scikit-hep/uproot5/blob/v5.7.7/src/uproot/writing/writable.py).

ROOT independently reopens every writer output after timing and checks the
finalized container, TTree and branch schema, basket boundaries and extents,
and every entry. Each read reduction must match an independently calculated
result. The report retains failed trials and their reasons, and summaries
use only qualified trials.

Each trial starts a fresh worker. The harness pre-reads the input file before
each measured scan as a warm-cache attempt. Process startup and runtime imports
are outside file-operation timing. Linux `VmHWM` reports approximate
fresh-process peak RSS in KiB and includes runtime setup and writer input.
froot's accounted peak comes from its file owner, whose budget excludes
caller input, destination storage, stacks, and OS caches.
[Linux process status](https://man7.org/linux/man-pages/man5/proc_pid_status.5.html).

Logical MB/s counts four bytes per selected or written value, with one MB
equal to 1,000,000 bytes. The report records source-range counters, ROOT's
stored and uncompressed basket sizes including key headers, and Linux
storage-layer byte counters separately. Metrics unavailable from a comparator
are recorded as null. [Linux process I/O](https://man7.org/linux/man-pages/man5/proc_pid_io.5.html).

## Run

Use the repository's pinned Nix shell and an available `uv` executable.
The library path below lets binary Python wheels find the shell’s C++ runtime.
Use a Linux x86-64 machine with `findmnt` and an existing `--storage-dir`
to select a particular filesystem.

```sh
nix develop
bench_python_dir=$(mktemp -d)
uv venv "$bench_python_dir/venv"
uv pip install --python "$bench_python_dir/venv/bin/python" -r benchmarks/ttree_primitives/requirements.txt
bench_cxx_library=$(c++ -print-file-name=libstdc++.so.6)
LD_LIBRARY_PATH="${bench_cxx_library%/*}${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
  "$bench_python_dir/venv/bin/python" -B benchmarks/ttree_primitives/run.py \
  --output "$bench_python_dir/primitives.json"
```

The default is seven fresh trials per engine, operation, and profile. The
runner rotates engine order and retains all samples and median, range, and
median absolute deviation summaries. It generates inputs with ROOT's
reproducible file mode and records hashes for the inputs, outputs, and harness.
For a short smoke run use `--trials 1 --startup 129 --sustained 32801`.

```sh
python3 -B -m unittest discover -s benchmarks/ttree_primitives
```

## Reference run

All 84 trials qualified on one logical CPU of a Ryzen 7 3700X, with ext4 on
NVMe storage. The table shows median end-to-end elapsed time in milliseconds.
Full samples, median absolute deviations, and output validation records are
in the [reference run](reference.json).

| Profile | Operation | froot | ROOT | uproot |
| --- | --- | ---: | ---: | ---: |
| Startup | Read | 0.201 | 93.585 | 10.063 |
| Startup | Write | 10.019 | 122.011 | 10.291 |
| Sustained | Read | 16.970 | 106.919 | 30.673 |
| Sustained | Write | 123.279 | 309.344 | 136.226 |

Startup writes varied substantially. The slowest froot startup write took
94.5 ms, including 86.3 ms of setup. The slowest uproot startup write took
103.5 ms, including 101.6 ms in the finish phase. The phase samples locate the
variation within these runs. Release threshold calibration is tracked in the
milestone. [Performance gates](../../docs/design/acceptance-gates.md).
