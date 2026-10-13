# Root key inspection corpus

Ticket: [#21](https://github.com/denehoffman/froot/issues/21).

`manifest.json` records SHA-256 hashes, sizes, the exact ROOT 6.40.04 Nix prefix,
compiler/features, observed key inventories and expected payloads. `producer.cxx`
creates and reopens the fixtures without recovery, independently checking every
payload and verifying uncompressed record sizes. ROOT is development tooling;
the Rust runtime and routine tests do not link or invoke it.

- `keys.root`: TNamed keys with the same name and cycles 1/2 (cycle 2 kept), a TH1D payload
  unavailable for decoding in this slice, and a 300-byte extended TString title.
- `empty.root`: a finalized empty root directory with zero indexed keys.

Run `python3 tests/fixtures/root_keys/generate.py --check` for ROOT-free hash
verification. Run `direnv exec . python3 tests/fixtures/root_keys/generate.py
--verify` for independent ROOT readback and inventory/hash verification. Run
the same command without an option to regenerate both binaries and the manifest.
UUIDs/timestamps may differ; regeneration updates hashes. Stable relative stored
filenames keep the tested descriptor/mutation offsets independent of checkout
location. Any producer/layout change requires updating and reviewing expectations.

The public integration test `tests/root_file.rs` retains traceable mutations of
these bytes: bad magic/file extents/bootstrap record, key-list location/count,
key sizes/string length/record location/parent identity, unsupported versions,
and truncation. They assert contextual failures without partial inventories.
Synthetic caller sources additionally inject incomplete I/O. Malformed variants
are generated in memory and are not expected to pass ROOT readback.

This corpus qualifies only root descriptors in the initial small uncompressed
profile. It does not qualify payload decoding, nested directories, compression,
large-position layouts or the complete TTree/RNTuple compatibility inventory.
