# Root key inspection corpus

Tickets: [#21](https://github.com/denehoffman/froot/issues/21) and
[#22](https://github.com/denehoffman/froot/issues/22).

`manifest.json` records SHA-256 hashes, sizes, the exact ROOT 6.40.04 Nix prefix,
compiler/features, observed key inventories and expected payloads. `producer.cxx`
creates and reopens the fixtures without recovery, independently checking every
payload and verifying uncompressed record sizes. ROOT is development tooling;
the Rust runtime and routine tests do not link or invoke it.

- `keys.root`: TNamed keys with the same name and cycles 1/2 (cycle 2 kept), a TH1D payload
  unavailable for decoding in this slice, and a 300-byte extended TString title.
- `empty.root`: a finalized empty root directory with zero indexed keys.
- `directories.root`: root/nested/deep/empty directories, duplicate names
  across cycles and directories, literal `/` and `;` in an ordinary key name,
  a non-UTF-8 key name, a histogram, and a kept directory key. TNamed payload
  names intentionally differ from stored key names.

The directory manifest uses hex for raw stored name/title/class bytes. ROOT's
own TString reader extracts the physical class label; `root_class_hex` records
ROOT's displayed class separately. Stored `TDirectory` is displayed by ROOT as
`TDirectoryFile`; froot preserves the raw label. Packed timestamps, physical
properties, directory links, key lists/counts and KEEP status are recorded.

Run `python3 tests/fixtures/root_keys/generate.py --check` for ROOT-free hash
verification. Run `direnv exec . python3 tests/fixtures/root_keys/generate.py
--verify` for independent ROOT readback and inventory/hash verification. Run
the same command without an option to regenerate both binaries and the manifest.
UUIDs/timestamps may differ; regeneration updates hashes. Stable relative stored
filenames keep the tested descriptor/mutation offsets independent of checkout
location. `--directories` regenerates only the directory fixture and refreshes
the full manifest, preserving the original key/empty binaries. Any producer/layout
change requires updating and reviewing expectations.

The public integration test `tests/root_file.rs` retains traceable mutations of
these bytes: bad magic/file extents/bootstrap record, key-list location/count,
key sizes/string length/record location/parent identity, unsupported versions,
and truncation. They assert contextual failures without partial inventories.
`tests/directories.rs` checks nested lookup, scope/foreign handles, ambiguity,
literal bytes, absent exact cycles, source failures, directory-header/index
mutations, shared-budget pressure/retry and view ownership. A kept directory's
index can encode a negative cycle while its physical key retains the positive
cycle; navigation verifies the same positive identity and preserves the index
KEEP flag. Other mismatched key-header bytes are rejected.
Synthetic caller sources additionally inject incomplete I/O. Malformed variants
are generated in memory and are not expected to pass ROOT readback.

This corpus qualifies directory descriptors and explicit navigation in the
initial small uncompressed profile. It does not qualify object payload decoding, compression,
large-position layouts or the complete TTree/RNTuple compatibility inventory.
