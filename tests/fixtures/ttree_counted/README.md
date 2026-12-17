# TTree counted primitive arrays

ROOT 6.40.04 produces an events TTree with a signed `Int_t` counter named
`n`, a primitive `ids[n]` branch, and a `pairs[n][2]` branch with a fixed
inner dimension. Both dependent leaves refer to the same stored counter leaf.
The fixture includes a whole basket with zero array elements and three
different basket boundary sequences. [ROOT leaf-count reference](https://root.cern.ch/doc/v640/classTLeaf.html).

The verifier opens the producer and fresh raw and zlib Rust outputs with
ROOT. It checks the resolved leaf references, native widths, fixed lengths,
every counter and array value, and the branch basket ranges. It independently
checks the entry payloads and offset words in those baskets. The manifest
records the layouts and hashes. Routine Rust tests use committed fixture
bytes and write to memory.

```sh
cargo test --locked --test ttree_counted
python3 tests/fixtures/ttree_counted/verify.py --check
direnv exec . python3 tests/fixtures/ttree_counted/verify.py --verify
```

Use `--generate` to replace the producer fixture and manifest or
`--record-layout` to refresh verification against the committed file.

## Unsigned counter

`unsigned.root` was produced by ROOT 6.40.04 with
`make_unsigned_counted.C`. It stores `NumBeam` as `UInt_t` and
`Beam__PID` as an `Int_t` array counted by that leaf. The five
rows have counts 0, 1, 2, 3, and 0. The path writer regression
skims three of them and C++ ROOT checks their types, count-leaf
identity, and values.

SHA-256 `940a1a7099c098eb91ac865219b202d299ae76d29b30f05b8e938e0bec80cb1b`.
