# Seeded TTree cases

The [Rust integration test](../../ttree_generated.rs) generates up to 34 rows
per seed. Eight seeds exercise raw output and zlib output when enabled. The
cases vary append sizes, flush points, basket targets, batch partitions, and
projection order. They compare the generated inputs with scalar typed and
dynamic views, fixed arrays in leaf-list records, counted arrays with fixed
inner dimensions, and byte strings. Values include zero-entry trees and empty arrays,
signed integer extrema, signed zero checked by bits, and non-UTF-8 bytes.

[mutations.tsv](mutations.tsv) records 64 cases derived from five pinned ROOT
producer fixtures. Each row names its seed, mutation, base fixture, and byte
offset. The last column gives the replacement bytes in hex, marks a truncation
at the offset, or gives the populated prefix length for an injected short read.
The Rust test checks the public file, object, metadata, and batch interfaces.
Cases cover framing, invalid offsets and metadata references, unadmitted class
versions, negative and mismatched counts, unknown compression methods, and
damaged codec data. Where a codec is disabled, a basket that needs it reports
the feature error. The short-read case checks the source error's kind and
message. The count mutations preserve the earlier published row and check that
the failed batch leaves its retained memory accounting unchanged.

Use the focused Rust test for routine checks, with `--no-default-features`
for the minimal profile. `--nocapture` shows seed and mutation coordinates
while running. A failing seed can be reduced by retaining the named fixture,
recorded byte replacement, and first failing public read in a focused test.

```sh
cargo test --locked --offline --test ttree_generated
cargo test --locked --offline --no-default-features --test ttree_generated
python3 -B tests/fixtures/ttree_generated/verify.py --check
direnv exec . python3 -B tests/fixtures/ttree_generated/verify.py --verify
```

Each reader or writer has a 2,000,000-byte owner budget. The replay runs the
test executable in a child process with a 20-second deadline. The selected
generated files are smaller than 64 KiB each. The replay reproduces the
mutation trace and hashes for the input fixtures, input values, and generated
outputs from the [manifest](manifest.json). It keeps the generated files in a
temporary directory.

`--verify` also uses ROOT 6.40.04 to reopen both Rust outputs for seeds `0`,
`23`, and `0xc0de` under each transport. It verifies TTree metadata compression,
leaf types and dimensions, shared counters, counts, exact row values, and the
byte strings against the generated writer inputs. ROOT can return zero bytes
for an empty C string. The oracle requires a decoded terminator and compares
the value in that case. The selected valid cases cover zero rows and empty
strings following nonempty rows. Use `--record` to refresh the manifest and
trace after the ROOT checks pass.
