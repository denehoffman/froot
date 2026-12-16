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
or page. The two columns cycle through 1,999 and 4,093 distinct values.
These inputs compress well. Compare runs on the same case since the single
branch contains half the data of the two-column cases.

- `unit_entries` is the target basket or page size. RNTuple clusters
  have up to 65,536 entries.
- `append_entries` is the maximum number of rows in each call. Raw cases
  compare one large append with repeated appends of 1,024 entries.
- zlib level 4 covers 8,192 and 16,384 entries per unit. Fast LZ4 covers
  16,384. A full unit of 16,384 four-byte values is exactly 64 KiB.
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
