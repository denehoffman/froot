# Two-version custom streamer qualification

ROOT 6.40.04 builds two isolated dictionaries for `ExternalRecord`. The class
has the same persistent members and checksum in both versions. Its handwritten
C++ streamer writes the `TObject` base first. Version 1 writes ID, energy and
momentum in that order. Version 2 writes momentum, energy and ID. The momentum
field uses the ordinary counted TVector3 3 representation.

Each producer file contains a standalone object and seven unsplit TTree
entries. The independent Rust consumer depends on the public froot crate.
Its [codec](codec.rs) also builds as part of the RNTuple integration test
and the TTree benchmark. It lives outside the nested consumer package so
Cargo includes it in the froot source archive. The consumer
registers exact codec versions, builds logical records using checked builders,
and declares class metadata and exact child versions for writing. The Rust
tests check retained source evidence, unsigned IDs, signed zero, batch values,
registration replacement, a malformed child version, and refusal of cooperative
workspace under the owner limit. Registry replacements apply to future plans.

The ROOT verifier reads fresh Rust files converted in both directions. It
checks all coordinates, base properties, and event values, as well as the
class and child versions and checksums, and the finalized file extent.
The manifest records the producer files and the fresh Rust output hashes.

```sh
cargo test --locked --manifest-path tests/fixtures/custom_streamers/consumer/Cargo.toml
python3 tests/fixtures/custom_streamers/verify.py --check
direnv exec . python3 tests/fixtures/custom_streamers/verify.py --verify
```

Use `--generate` under the pinned environment to rebuild the ROOT producer
files and refresh the manifest. Use `--record-outputs` to retain the existing
producer files and record intentional Rust output changes.
