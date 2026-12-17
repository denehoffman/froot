# Local TTree and RNTuple write benchmark

Run `cargo bench --locked --bench write` to time complete in-memory writes.
Add `--no-default-features` for raw output only. The benchmark generates its
own data and needs no external ROOT installation.

| Dataset | Public API | Input |
| --- | --- | --- |
| `ScalarTree` | `FileWriter::append` | One `i32` branch |
| `ScalarTreeWithToken` | `FileWriter::append` with a cancellation token | One `i32` branch, raw only |
| `TTree` | `MultiFileWriter::append_scalar_columns` | `i32` and `f32` branches |
| `RNTuple` | `RNTupleWriter::append_fields` | `i32` and `f32` fields |

Each case writes 262,147 entries, leaving three entries in the last basket
or page. The default `FROOT_INPUT=cyclic` columns repeat after 1,999 and
4,093 values. Set `FROOT_INPUT=mixed` for increasing event numbers and
deterministic floats in [1, 2) with pseudorandom mantissas. Compare runs on
the same case since the single branch contains half the data of the two-column
cases.

- `unit_entries` is the target basket or page size. RNTuple clusters
  have up to 65,536 entries.
- `append_entries` is the maximum number of rows in each call. Raw cases
  compare one large append with repeated appends of 1,024 entries.
- `zlib` is level 4 at 8,192 and 16,384 entries per unit. `zlib-1`,
  `zlib-9`, fast LZ4 and `zstd-5` use 16,384 entries. A full unit of
  16,384 four-byte values is exactly 64 KiB.
- `file_bytes` includes metadata and shows when compression falls back
  to raw storage. `peak_bytes` is the peak charge against the 64 MiB writer
  budget. It excludes the caller's input and destination buffers.

The CSV reports `median_us` over seven writes by default. Set
`FROOT_SAMPLES` to an odd positive integer to change the sample count.
Each sample starts with a new `Cursor<Vec<u8>>`, creates the writer,
declares the schema, appends the data, calls `finish` and records peak
usage. There is no disk I/O in the measurement.

Input generation, the warm-up write and reading every warm-up value back
happen outside the timer. Each timed result must have the same file bytes
and peak charge as its warm-up. To compare revisions, use the same Rust
toolchain and features and alternate the order of the binaries across runs.

## Compare with CERN ROOT

With Python 3, a C++20 compiler and ROOT on `PATH`, run either command
from the repository root. The comparison was tested with ROOT 6.40.04.

```sh
python3 benchmarks/write/compare_root.py
FROOT_INPUT=mixed FROOT_SAMPLES=3 python3 benchmarks/write/compare_root.py
```

The script uses `root-config` and `CXX` (default `c++`) to build the C++
writer in a temporary directory. It sets `FROOT_BENCH_OUTPUT` to a new
directory there so the Rust harness saves each warm-up file. ROOT opens
these files and loads the exact same input values before timing its writes.

Both timers include in-memory file creation, schema setup, filling and
finalization. froot appends whole columns to a `Cursor<Vec<u8>>`. ROOT
calls `Fill` for each entry in a `TMemFile`. ROOT flushes TTree baskets
at the same entry boundaries, and uses direct 32-bit RNTuple columns,
matching page sizes, checksums and 65,536-entry clusters. Implicit
multithreading is disabled. ROOT reopens its own warm-up output and checks
all values and storage boundaries. Warm-up file transfers, validation,
compilation and process startup are outside the timers.

The CSV gives median microseconds and logical file lengths for both
writers. `root_over_froot` divides ROOT time by froot time. Above one
means froot finished sooner. These are complete public writer workloads.
The row and batch APIs have different per-entry costs, so the ratio
also reflects that difference. It cannot isolate codec speed or predict
disk throughput. Compression ratios can differ even at matching settings.
The cancellation and repeated-append cases remain froot-only.
