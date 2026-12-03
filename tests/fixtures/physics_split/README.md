# Split physics qualification

The pinned ROOT 6.40.04 producer enables splitting for TLorentzVector 4 and
TVector3 3, then requests deep splitting. The independent reopen asserts the
stored `TBranchElement` classes, class versions, checksums, element IDs,
streamer types, record-group dependencies, and basket counts. The manifest
records the actual hierarchy, leaf types and basket seek positions, lengths
and entry ranges. Container branches carry no baskets. ROOT also reads
every event back into the physical classes and checks coordinates, IDs,
status bits, and signed zero.

The Rust fixture exercises nested momentum, `TObject` base navigation, direct
f64 and u32 selection, and original entry coordinates across basket boundaries.
An unrelated float array remains unsupported while other selections work. The
byte-source test checks that only the selected member's complete baskets are
fetched. The status regression sets the persistent-reference bit in the
second stored `p4.TObject.fBits` basket. That member fails explicitly at the
affected entry, and earlier batches and separately selected values remain usable.

The admitted split layout qualifies one scalar member per projection. A
`TObject` status leaf uses the stored offset table and yields the persisted
four-byte status word when it carries no reference. No process-ID resolution
is performed. Whole-record reconstruction, unknown split classes, split
collections, and split output are outside this profile.

```sh
cargo test --locked --test physics_split
python3 tests/fixtures/physics_split/verify.py --check
direnv exec . python3 tests/fixtures/physics_split/verify.py --verify
```

Use `--generate` in the pinned environment to rebuild the fixture and its
manifest. Use `--record-layout` to retain the producer bytes and refresh the
independent inventory.
