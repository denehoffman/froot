# Seeded RNTuple cases

Eight seeds generate files with up to 28 entries per dataset in raw and zlib
profiles. The test varies append sizes, page and cluster lengths, flush points,
batch partitions, and variant projection order. It checks typed and dynamic
scalar values, vectors of fixed arrays, variant coordinates and valueless
entries, streamed TVector3 records selected from a pinned producer, and linked
attributes with overlapping or empty ranges. Seeded reads of existing ROOT
files also cover deferred values and aliases across representation changes.

Each writer has a 2,000,000-byte owner budget. Each reader has a 512 KiB owner
budget. The tests finish using already reserved writer storage and retry a
read after budget pressure while retaining the preceding batch. The replay
allows 20 seconds for the test executable and limits generated artifacts to
less than 64 KiB each.

[mutations.tsv](mutations.tsv) records 24 replays across eight malformed cases.
Each replaces one byte in a pinned producer fixture. The optional half-open
`sealed_body` range identifies the original page or envelope whose following
eight-byte checksum is recomputed after the edit. The trace records the seed,
fixture, offset, original and replacement bytes, and observed error. The test
checks error context, unchanged read progress, and release of unpublished
storage. After a locator error, the preceding batch stays usable and the
independent scalar field still reads.
Use `--nocapture` on the Rust test to show the active seed and mutation.

The [manifest](manifest.json) pins the producer paths and hashes, mutation
trace, and selected generated inputs and outputs. With `--verify`, ROOT 6.40.04
independently reads both output profiles for seeds `0`, `23`, and `0xc0de`.
Its oracle checks the generated values, variant tags and case coordinates,
streamed class and TObject fields, stored compression, linked ranges, and
hidden attribute keys.
Use `--record` after a reviewed corpus change to refresh both evidence files
after the oracle passes.

```sh
cargo test --locked --offline --test rntuple_generated
cargo test --locked --offline --no-default-features --test rntuple_generated
python3 -B tests/fixtures/rntuple_generated/verify.py --check
direnv exec . python3 -B tests/fixtures/rntuple_generated/verify.py --verify
```
