# Native RNTuple scalars and fixed arrays

The C++ oracle builds and independently reads the fixtures with ROOT 6.40.04
from the repository `flake.lock`. The producer stores 53 entries with packed
Boolean, signed and unsigned integers of every supported width, and full-width
floats. The float cases include negative zero, NaNs with payloads, infinities,
and subnormals. The arrays are `std::array` with dimensions `[2, 1, 3]` and
`[5]`, plus a producer C array of dimensions `[2, 3]`. The small ROOT page
target splits rows of the nested matrix across physical pages. See the
[ROOT binary format](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

The Rust writer emits one canonical encoding per field and uses `std::array`
as its fixed array target. The readback test generates a fresh Rust file and
uses ROOT to verify every column and every value, comparing floating-point bits
directly. The manifest records both file fingerprints, the observed column
codes, leaf field IDs, types, widths, and the page inventory fingerprint.

The Rust tests cover dynamic columns, typed mappings, row and cluster
boundaries, mismatched append shapes, oversized targets, and an incorrect
scalar-element offset in a nested array's page list with a recomputed checksum.

```sh
cargo test --locked --no-default-features --test rntuple_native
python3 tests/fixtures/rntuple_native/verify.py --check
direnv exec . python3 tests/fixtures/rntuple_native/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_native/verify.py --generate
```
