# Dense split TClonesArray qualification

Pinned ROOT 6.40.04 writes genuinely split `TClonesArray` 4 branches for
`TLorentzVector` 4 and `TVector3` 3. Its independent readback verifies the
master and member branch kinds, both count links, the array lengths, each
slot's ordering and values, element IDs and status bits, and signed zero.
The count branches carry one signed integer per entry. Member baskets carry
one contiguous scalar block per event, including empty spans when the count
is zero. The Python verifier checks those spans and counts in the committed
producer bytes. The manifest records each branch's metadata and basket ranges.

ROOT elides the `TObject` base nodes in this layout. Member class evidence,
streamer IDs and the physical paths identify the base fields and the nested
momentum fields. The logical sequences retain these record groups. The master
stores the slot count and contained class name. Its baskets carry no standalone
array header with a name, lower bound, or array status bits.

The twelve events include alternating lengths, consecutive empty entries,
and a basket containing only empty member entries. Several members flush on
their own schedules so entry ranges differ from the count branch. Rust tests
exercise whole collections, a projected momentum member, exact basket reads,
and failures caused by an invalid count or a persistent-reference status bit.

```sh
cargo test --locked --test clones_split
python3 tests/fixtures/clones_split/verify.py --check
direnv exec . python3 tests/fixtures/clones_split/verify.py --verify
```

Use `--generate` to rebuild the fixture in the pinned environment. Use
`--record-layout` to refresh the manifest from the committed bytes.
