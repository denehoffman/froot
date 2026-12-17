# Embedded RNTuple discovery fixtures

`producer.cxx` uses ROOT 6.40.04 from the repository's `flake.lock` to append
finalized RNTuples to ordinary `TFile` containers. Both files contain `events`
with event IDs 42 and 99, hit lists `[1, 2, 3]` and `[]`, and float arrays
`[1.5, -1.5]` and `[2.5, -2.5]`. Each entry occupies its own cluster group.
`mixed-raw.root` also contains a TTree named `legacy`, a `TNamed` named `label`,
and the empty RNTuple `empty` in the literal directory `hits.v1`.
`compressed.root` uses zlib for the header and footer and exercises ROOT's split
integer, index, and real column encodings.

`empty-schema.root` contains two entries with no fields, produced by invoking
`root -l -b -q empty_schema.C` with the same pinned ROOT release.

The pinned oracle reopens both files with ROOT and checks the stored values and
ordinary objects. `manifest.json` records the file hashes, anchor envelope extents,
field hierarchy, physical column codes, widths, and cluster group ranges observed
by ROOT. The anchor class version is 2 and the binary format version is 1.0.2.0.
The pinned reader and the binary format specification describe the layouts used
here. [ROOT anchor reader](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/src/RMiniFile.cxx),
[ROOT binary specification](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

```sh
direnv exec . python3 tests/fixtures/rntuple_discovery/verify.py --generate
direnv exec . python3 tests/fixtures/rntuple_discovery/verify.py --verify
python3 tests/fixtures/rntuple_discovery/verify.py --check
cargo test --locked --test rntuple_discovery
cargo test --locked --no-default-features --test rntuple_discovery
```

The Rust tests derive the mutation locations from the fixture's key and envelope
extents. They modify individual checksums, the anchor epoch, the header locator,
envelope type and associations, feature flags, field count, field parent, UTF-8
name, and physical width. Structural cases recompute the enclosing checksum so
they reach the targeted check. The same-epoch compatibility case also updates
the header association hashes in the footer and page-list envelopes.
