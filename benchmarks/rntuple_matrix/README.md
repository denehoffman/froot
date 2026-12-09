# RNTuple workflow benchmarks

The matrix uses the [primitive benchmark harness](../ttree_primitives/README.md)
to compare equivalent RNTuple operations for
[#95](https://github.com/denehoffman/froot/issues/95). Pinned ROOT 6.40.04
generates each startup and sustained fixture. A separate Python calculation
derives the expected reductions directly from the fixture formulas.

| Profile | Full scan and copy payload | Projected scan |
| --- | --- | --- |
| Native | `id: int32` and `hits: vector<array<int32,2>>`, including empty vectors. The reduction consumes the vector length and both coordinates of each hit. | Read `id` only. |
| Streamed | Unsplit `TVector3` with XYZ, the `TObject` unique ID, and persisted bits. | Consume X after decoding the enclosing object. |
| Attributes | Owner IDs and the hidden, linked `quality` attribute set with half-open ranges and signed `code`. The fixture includes empty ranges. The copy preserves the link, its empty ranges, and every payload. | Consume IDs of nonempty linked rows fully contained in the middle half of the owner range. |

The compiled ROOT and froot workers qualify for every operation. Uproot
5.7.7 qualifies for native reads and writes using Awkward and explicit
`mkrntuple` creation. The pinned streamed fixture raises
`NotImplementedError` in uproot, and the linked attribute anchor is
unavailable as a readable field or key. Compiled, single-slot RDataFrame
`Foreach` actions qualify for both native read selections. Native
`Snapshot` consumes the same values in a typed callback that converts
`RVec` back to the exact stored vector type. The RDataFrame source does
not expose the streamed `position` column, and no linked-attribute workflow
was qualified. The report records these capability gaps per operation.
[uproot RNTuple documentation](https://uproot.readthedocs.io/en/latest/basic.html)
[ROOT RDataFrame reference](https://root.cern.ch/doc/v640/classROOT_1_1RDataFrame.html)

## Timing and readback

Each measurement launches a fresh, single-worker process. The runner
pre-reads the whole source as a warm-cache attempt and rotates engine order.
Read time covers file open through consumption of the last selected value.
Write time covers source open, decode, creation and population of a new
destination, finalization, file synchronization, and destination close.
The ROOT and uproot workers sync the finalized file through a reopened
descriptor. froot requests `Durability::FileSync` and checks the receipt.
The runner times cache preparation separately. Compilation, fixture generation,
worker launch and imports, and output verification are outside the sample.
Lazy setup triggered during the operation is timed.

The ROOT direct reader disables the cluster cache. RDataFrame uses its
internal reader defaults. Any lazy setup and JIT during `FromRNTuple`,
`Foreach`, or `Snapshot` fall inside the timed interval. Snapshot uses
fixed 1 KiB page targets and ROOT's default byte-based cluster limits.
Its finalization is inside the Snapshot call, so it contributes to the
end-to-end time without a separate finish measurement. Uproot
uses a memory-mapped source, disabled object and array caches, and synchronous
decompression and interpretation executors. The froot paths use a 4 MiB
decoded batch target and a 64 MiB accounted memory budget per file owner.
For linked attributes, froot
writes the owner before appending the attribute ranges, and ROOT interleaves
range creation with the owner fill. Both workers preserve the same ranges and
values. [ROOT attribute reader reference](https://root.cern.ch/doc/v640/classROOT_1_1Experimental_1_1RNTupleAttrSetReader.html)

An independent ROOT readback checks every timed destination against the
source formulas and the required schema, streamed class checksum, and
attribute linkage as applicable. It inspects the finalized file,
header and footer, physical columns, clusters, page locations and byte
counts, and zlib framing. The profile requests zlib level 4 and allows
individual raw pages. Samples qualify only after the expected reduction
and, for writes, ROOT readback succeed. Invalid measurements stay in the report
and are excluded from summaries.

The JSON report includes fixture and output fingerprints, software pins,
compiler flags, machine and storage configuration, source access and storage
I/O counters where observable, and Linux `VmHWM` in KiB. froot's source and
destination accounted peaks measure each owner's managed storage separately.
The owner budgets exclude caller input, destination file storage, stacks,
and OS caches. Logical bytes count
the consumed values. The attribute full reduction counts owner rows and
attribute rows as operations, and the projected reduction counts returned
attribute IDs. The owner entry count is recorded separately.

## Run

Use the pinned Nix shell on x86-64 Linux with `/proc` and `findmnt`, and the
Python dependencies shared with the primitive benchmark. The library path
lets the pinned wheels load the shell C++ runtime.

```sh
nix develop
bench_python_dir=$(mktemp -d)
uv venv "$bench_python_dir/venv"
uv pip install --python "$bench_python_dir/venv/bin/python" -r benchmarks/ttree_primitives/requirements.txt
bench_cxx_library=$(c++ -print-file-name=libstdc++.so.6)
LD_LIBRARY_PATH="${bench_cxx_library%/*}${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
  "$bench_python_dir/venv/bin/python" -B benchmarks/rntuple_matrix/matrix.py \
  --output "$bench_python_dir/rntuple-matrix.json"
```

The defaults are seven trials per configuration, 129 startup rows, 32,785
sustained rows, and a 512-entry batch limit. For a short replay add
`--trials 1 --startup 65 --sustained 257 --batch 64`. Use `--storage-dir`
to select the filesystem for generated sources and temporary outputs.

## Shared-host results

Two trials per configuration qualified across all six profiles, totaling 64
reads and 32 writes. The run used one logical CPU. The
[complete report](shared-run.json.xz) records the measured values and readback
details. Use `xz -dc shared-run.json.xz` to read the JSON. Controlled release
calibration and the TTree reference replay are tracked in
[the calibration report](CALIBRATION.md).
