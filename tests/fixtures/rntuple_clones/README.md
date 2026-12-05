# Objectwise RNTuple clones

ROOT 6.40.04 writes `producer.root` with two explicit `RStreamerField`
`TClonesArray` version 4 fields. They contain TLorentzVector version 4 and
TVector3 version 3, respectively. The first value of each field has zero slots
and carries the serialized contained class and version. Later rows cover
dense arrays, internal holes, trailing holes, and arrays containing only
holes. The values preserve raw name bytes, positive and negative lower
bounds, and object identifiers and persisted status bits.

The C++ oracle follows the real index and Byte columns, decodes each exact
interval into a fresh array, and independently verifies all rows through
ROOT's RNTuple reader. It checks array and element declarations, each slot,
and every component. Rust writes a file for each configured contained class
through the same public objectwise encoder used by the classic clones tests.
ROOT's producer supplies the outer class identity in its field descriptor and
encountered nested StreamerInfo in the dataset dictionary. The Rust outputs
also include the outer StreamerInfo declaration.

Run these commands from the repository development shell.

```sh
cargo test --locked --offline --no-default-features --test rntuple_clones
python3 tests/fixtures/rntuple_clones/verify.py --verify
```

Use `--check` for the producer checksum without ROOT. Use `--generate` to
regenerate the producer and manifest, or `--record-layout` to refresh the
manifest for the existing producer. ROOT timestamps blob records during
regeneration.
