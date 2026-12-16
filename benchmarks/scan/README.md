# Local TTree scan benchmark

Run `cargo bench --locked --bench scan` to measure the public iteration APIs
with no external data files or ROOT installation. Add `--no-default-features`
for just the uncompressed cases.

Each fixture has 262,147 entries. The final short batch catches lost end
entries. Each scan checks a count and an order-sensitive sum against the
original inputs.

- **Branch** reads `tree.branch::<i32>("x")?.batches()?` and sums the values
  weighted by their one-based positions.
- **Rows** reads `tree.rows()?`, keeps entries with `x >= 0` and weights
  `y` by its position among the accepted entries. The 32-branch case puts
  30 extra branches between `x` and `y` to exercise wider schemas.

| Storage | Entries per basket | What to look for |
| --- | ---: | --- |
| Raw | 64 | Cost of finding the relevant baskets in a long index |
| Raw | 1,024 | Control with one basket per full batch, for 2 and 32 branches |
| Raw | 8,191 | Reuse when basket and batch boundaries drift apart |
| zlib level 4 | 16,384 | Repeated decompression across batches |

Fixture generation and one warm-up scan per case happen outside the timer.
Each timed scan opens a fresh reader over the same in-memory bytes, discovers
the tree, prepares the selection, iterates, computes the reduction and drops
the reader. The file budget is 64 MiB. There is no disk I/O in the scan.

The CSV reports median microseconds over seven scans by default. Set
`FROOT_SAMPLES` to a positive odd count to change it. `reads` and `bytes`
count source requests after opening the tree. `peak_bytes` is the peak
charged to the file owner over its lifetime, excluding the input buffer.
Repeated scans must agree on all three counters.

For comparisons, build both revisions with the same benchmark source, Rust
toolchain and features. Alternate the release binaries on an idle machine
and compare corresponding cases. Treat these as local timings. The
[extended TTree matrix](../ttree_matrix/README.md) covers file-backed workloads
and comparisons with other readers.
