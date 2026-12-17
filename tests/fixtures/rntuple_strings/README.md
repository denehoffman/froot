# Native RNTuple byte strings

ROOT 6.40.04 from the repository `flake.lock` generates and reads the
`producer.root` and `index32.root` fixtures. The fixtures store the same 15
entries across three clusters with unsplit Index64 and Index32 respectively,
and a Char column for the bytes. The middle cluster contains only empty strings.
Other entries include embedded zeros, invalid UTF-8, and strings longer than
individual pages. An independent C++ oracle verifies every byte and the scalar
`entry` field in both fixtures and in fresh Rust output. The writer always uses
Index64 and Char for its raw checksummed `std::string` columns. [ROOT binary format](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

The committed manifest records fingerprints, encoding widths, cluster column
extents, and page-inventory hashes. The Rust tests exercise partial batches,
retained results, explicit UTF-8 checks, retryable budget pressure, and a
nonmonotonic index with an otherwise valid checksum.

```sh
cargo test --locked --no-default-features --test rntuple_strings
python3 tests/fixtures/rntuple_strings/verify.py --check
direnv exec . python3 tests/fixtures/rntuple_strings/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_strings/verify.py --generate
```
