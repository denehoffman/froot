# RNTuple collection indexes

ROOT 6.40.04 from the repository `flake.lock` produces the same dataset with
Index32, Index64, SplitIndex32, and SplitIndex64 columns. Thirty entries span
three clusters. They include byte strings, nested vectors, and optionals with
an empty middle cluster at every child coordinate. Small pages put cumulative
ends and repeated offsets on both sides of page boundaries. [ROOT binary format](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

The C++ oracle verifies the typed values and reads the cumulative ends through
ROOT's physical columns. The manifest records file, page, and decoded-index
fingerprints. ROOT can timestamp key headers when regenerating the files.
The Rust tests compare all four profiles through dynamic and typed reads and
reject overflow, decreasing page anchors, and mismatched child counts.

```sh
cargo test --locked --no-default-features --test rntuple_indexes
python3 tests/fixtures/rntuple_indexes/verify.py --check
direnv exec . python3 tests/fixtures/rntuple_indexes/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_indexes/verify.py --generate
```
