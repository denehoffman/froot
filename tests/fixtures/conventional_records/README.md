# Conventional inherited and embedded records

ROOT 6.40.04 generates ordinary class streamers for these declarations.
`RunEvent` version 1 inherits `RunBase` version 2, which inherits `TObject`
version 1. Each event embeds `HitPoint` version 3 and stores a mix of signed
and unsigned 32-bit integers and double precision values. The producer uses
the unsplit `TBranchObject` layout and includes a standalone float member under
the historical key `unsupported`. The reader now handles that member.

`measurements.root` tests all eleven ordinary primitive types, signed zero,
a singleton array, two-dimensional bins, boolean cuts and two `HitPoint`
members below the same parent. The ROOT verifier compares the generated
dictionary, all seven tree entries and the standalone object in both the
producer file and the output from the Rust integration test.

The Rust reader uses generic StreamerInfo interpretation. The Rust writer
uses the dictionary declarations in `declarations.rs` with the generic
conventional encoder. The [writer example](../../../examples/write_conventional.rs)
uses the same registered classes in a standalone object, a single-branch
writer and a schema-based skim. The ROOT oracle reopens all three outputs
and checks complete file extent, class versions and checksums,
inherited and embedded IDs and status, all scalars, and signed zero.

```sh
cargo test --locked --test conventional_records
python3 tests/fixtures/conventional_records/verify.py --check
direnv exec . python3 tests/fixtures/conventional_records/verify.py --verify
```

Run the pinned verifier with `--generate` to recreate the producer file and
update the manifest. Use `--record-outputs` to retain the producer bytes
and refresh the recorded Rust outputs after intentional changes.
