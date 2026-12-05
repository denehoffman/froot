# Native i32 RNTuple page fixtures

`producer.cxx` uses ROOT 6.40.04 from `flake.lock` to write an `events` RNTuple
in each ordinary `TFile`. Both profiles store two native signed 32-bit fields
in raw pages, with page checksums enabled in `checksummed.root` and disabled in
`unchecked.root`. The selected `event` field includes negative numbers and
both signed extrema. The `other` field stores the entry number plus five.

The two files contain 2,141 entries with cluster boundaries at 37 and 90 and
a new cluster group at 90. The final cluster's `event` column has 8,204 bytes
of page payload. Each `.pages` inventory gives the ROOT-observed cluster ID,
physical column ID, first global entry, number of elements, byte offset,
stored length, and checksum flag, in that order. `manifest.json` pins the source
revision and hashes both fixtures and inventories.

The compiled oracle opens both files and verifies every entry in both fields.
The Rust integration tests check the same values over different batch and page
boundaries, audit reads against the independent page inventory, and exercise
retryable pressure below the size of the last cluster's selected column. The
negative cases flip a sealed page byte or checksum, edit a page locator with a
new envelope checksum, create a partial overlap across cluster groups, or
change an unknown footer extension byte. The overlap test reads the same two
entries together and in separate batches. A companion case verifies identical
shared locations. The page checksum covers the stored page bytes and sits
immediately after them.
[ROOT binary format specification](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

```sh
direnv exec . python3 tests/fixtures/rntuple_i32/verify.py --generate
direnv exec . python3 tests/fixtures/rntuple_i32/verify.py --verify
python3 tests/fixtures/rntuple_i32/verify.py --check
cargo test --locked --test rntuple_i32
cargo test --locked --no-default-features --test rntuple_i32
```
