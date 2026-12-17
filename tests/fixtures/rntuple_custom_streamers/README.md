# Custom ROOT-streamed RNTuple versions

The two ROOT 6.40.04 producers use isolated dictionaries for the existing
`ExternalRecord` custom streamer. Both versions declare the same members and
checksum. Version 1 writes ID, energy, and momentum after the `TObject` base.
Version 2 writes momentum, energy, and ID. The class tags its own StreamerInfo
when writing the RNTuple fixture, and ROOT records the nested TVector3 v3
through the same recording buffer.

Both files use an explicit `RStreamerField`, a native row field, and small
pages. The oracle follows the stored index and Byte columns, verifies the body
version and complete consumption, checks the embedded declarations, and
compares every value through ordinary ROOT RNTuple readback. Rust uses the
same public custom encoder and decoder implementations as the classic
streamer fixtures. Each Rust output converts to the other version.

Run these commands from the repository development shell.

```sh
cargo test --locked --offline --no-default-features --test rntuple_custom_streamers
python3 tests/fixtures/rntuple_custom_streamers/verify.py --verify
```

Use `--check` to verify checked-in producer hashes without ROOT. Use
`--generate` to regenerate the producer fixtures or `--record-outputs` to
refresh the manifest with the existing producer fixtures. ROOT timestamps its
blob records during regeneration.
