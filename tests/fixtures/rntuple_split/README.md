# Lossless RNTuple scalar encodings

ROOT 6.40.04 from the repository `flake.lock` writes and independently reads
`raw.root` and `zlib.root`. Both contain two clusters and all full-width split
types: signed and unsigned 16-, 32-, and 64-bit integers, and 32- and 64-bit reals.
They also contain packed booleans and direct 8-bit integers. A split integer
array, a packed Boolean array, and a native pair exercise composed fields.
`raw.root` selects split representations explicitly and uses small pages.
`zlib.root` uses ROOT's default representations with zlib enabled. [ROOT binary format](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

The oracle verifies exact values and float bits, including signed zero, NaN
payloads, subnormals, and infinities. It inventories encodings, page sizes, and
the number of compressed scalar pages. The Rust tests check sliced batches and
reject invalid packed extents and fixed-array coordinates. The [native writer
oracle](../rntuple_native/README.md) verifies the writer's unsplit output.
Regeneration preserves values and page inventories. ROOT timestamps in key
headers can change the file fingerprints that `--generate` records.

```sh
cargo test --locked --no-default-features --test rntuple_split
cargo test --locked --features zlib --test rntuple_split
python3 tests/fixtures/rntuple_split/verify.py --check
direnv exec . python3 tests/fixtures/rntuple_split/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_split/verify.py --generate
```
