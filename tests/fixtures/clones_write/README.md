# Objectwise TClonesArray output qualification

`verify.py` uses ROOT 6.40.04 to regenerate the TClonesArray 4 StreamerInfo
declaration from the independently produced sparse fixture. It builds fresh
standalone and TTree files using the Rust writer, then reads both the
producer input and the Rust output with ROOT.

The standalone cases cover both contained classes, an empty collection, a
collection of holes, and a dense collection. Event cases cover both classes,
empty trees, and nine events with changing extents across baskets. The
verifier checks all slot positions, coordinates, persistent status bits and
IDs, names, lower bounds, class versions and checksums, and the finalized
file extent. Event reads use fresh arrays so that a hole cannot retain a
previous event's object. The event profiles exercise buffered and explicit
basket flushes.

```sh
python3 tests/fixtures/clones_write/verify.py --check
direnv exec . python3 tests/fixtures/clones_write/verify.py --verify
```

Run the script without arguments to refresh the manifest after reviewing
intentional output changes. The manifest records the pinned producer,
declaration, and fresh output hashes. Runtime encoding and decoding are
implemented in Rust.
