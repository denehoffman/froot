# Ordered TTree projection qualification

Pinned ROOT 6.40.04 generates and reopens a 2,048-entry tree with signed i32,
f64, unsplit `TLorentzVector`, and an unrelated fixed array. The scalar
branches flush at different entries. The object branch flushes every 128
entries. ROOT checks every selected value and reports the persisted basket
extents and entry ranges in the manifest.

The Rust tests project in caller order, bind a typed view to the second
field, and keep nested record and optional slot handles tied to the projected
schema. Pressure tests admit the largest needed basket with compact output,
under a limit smaller than the sum of the two required basket sizes. They
also cover retained batches, cache reuse and release, reduced intervals,
explicit retry, and a malformed later branch. Retry resumes at the first
unpublished entry. An oversized physical basket fails within the configured
limit even when the caller requests just one entry.

Independent ROOT readback checks all four projected records in a fresh Rust
output. It also checks mapped output that flattens a momentum member, renames
and narrows an event number, and supplies a new required category column.
A second mapped output verifies four string entries after a failed UTF-8
conversion. The text test uses the [pinned string producer](../ttree_strings/README.md).

```sh
cargo test --locked --test ttree_projection
cargo test --locked --test ttree_conversions
python3 tests/fixtures/ttree_projection/verify.py --check
direnv exec . python3 tests/fixtures/ttree_projection/verify.py --verify
```

Use `--generate` to rebuild the pinned input and manifest. Use
`--record-layout` to refresh verification against the committed producer bytes.
