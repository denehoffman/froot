# Native i32 RNTuple output

`verify.py` builds an independent C++ oracle with ROOT 6.40.04 from the
repository `flake.lock`. The Rust integration test generates fresh files in a
temporary directory through the public supplied-sink writer. ROOT opens each
completed `TFile`, checks its single `ROOT::RNTuple` key and native
`std::int32_t` field, and reads every value independently. The files cover an
empty dataset and nine signed values, including both extrema. The incremental
case has two cluster groups and four checksummed pages, including two short
pages. The zlib case has one compressed 256-entry page and a four-entry raw
fallback. The larger case uses two compression workers and exercises multiple
zlib blocks in one page followed by a 64 KiB page in one compressed block.
The Rust test checks the values after parallel compression, serial compression,
and fallback under a tight owner budget. The manifest pins the pure Rust
zlib output. The verifier also checks the accelerated writer against the
same C++ oracle, allowing the compressed sizes and bytes to differ.
The corresponding
ROOT-produced inputs are the [native i32 page fixtures](../rntuple_i32/README.md)
and the [codec corpus](../rntuple_codecs/README.md).

The committed manifest records the hashes and the page inventory observed by
ROOT. Each page row gives its cluster ID, element count, file offset, and stored
payload bytes. The payload length excludes the trailing checksum, as specified
by [the ROOT binary format](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

```sh
cargo test --locked --no-default-features --test rntuple_write
cargo test --locked --no-default-features --features zlib --test rntuple_write
direnv exec . python3 tests/fixtures/rntuple_write/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_write/verify.py --record-layout
```

The Rust tests also cover the incomplete state after flush, preflight memory
pressure, finish with existing reservations, and preservation of destination
ownership and progress after write, flush, or sync failures. Routine Rust tests
run independently of ROOT.
