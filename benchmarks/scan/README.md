# Local TTree and RNTuple scan benchmark

Run `cargo bench --locked --bench scan` to measure the public iteration APIs
with no external data files or ROOT installation. Add `--no-default-features`
for just the uncompressed cases.

Each fixture has 262,147 entries. The final short batch catches lost end
entries. Each scan checks a count and an order-sensitive sum against the
original inputs.

- **Values** reads `tree.branch::<i32>("x")?.batches()?` or
  `ntuple.field::<i32>("x")?.batches()?` and sums the values weighted by
  their one-based positions.
- **Rows** reads all columns with `rows()?`, keeps entries with `x >= 0` and
  weights `y` by its position among the accepted entries. The wide case
  puts 30 extra branches or fields between `x` and `y`.

The CSV identifies the dataset format and reports `unit_entries` per TTree
basket or RNTuple page. RNTuple clusters hold up to 65,536 entries.

| Storage | Basket entries | Page entries | What to look for |
| --- | ---: | ---: | --- |
| Raw | 64 | 64 | Finding relevant data in a long index |
| Raw | 1,024 | 1,024 | One storage unit per full batch, for 2 and 32 fields |
| Raw | 8,191 | 8,191 | Reuse as storage and batch boundaries drift apart |
| zlib level 4 | 16,384 | 8,192 | Repeated decompression across batches |

The zlib RNTuple case keeps the original 8,192-entry pages for comparisons
with earlier runs. The [write benchmark](../write/README.md) also covers
16,384-entry pages. The scan benchmark checks that each compressed file is
smaller than the original value arrays.

Fixture generation and one warm-up scan per case happen outside the timer.
Each timed scan opens a fresh reader over the same in-memory bytes, discovers
the dataset, prepares the selection, iterates, computes the reduction and drops
the reader. The file budget is 64 MiB. There is no disk I/O in the scan.

The CSV reports median microseconds over seven scans by default. Set
`FROOT_SAMPLES` to a positive odd count to change it. `reads` and `bytes`
count source requests after opening the dataset, including page lists
and checksums. `peak_bytes` is the peak charged to the file owner over its
lifetime, excluding the input buffer. Repeated scans must agree on all
three counters.

For comparisons, build both revisions with the same benchmark source, Rust
toolchain and features. Alternate the release binaries on an idle machine
and compare corresponding cases. The default build uses libdeflate for
both fixture generation at zlib level 4 and decompression. Switching to
`--no-default-features --features zlib` changes both paths. To isolate a
decoder change, keep the encoder fixed and check that the source byte
counts match, or give both binaries the same file.

Treat these as local timings. The
[TTree](../ttree_matrix/README.md) and [RNTuple](../rntuple_matrix/README.md)
matrices cover file-backed workloads and comparisons with other readers.
