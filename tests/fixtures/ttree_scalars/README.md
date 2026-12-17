# Ordinary TTree scalar qualification

Pinned ROOT 6.40.04 produces an uncompressed TTree with one branch for each of
the eleven ordinary scalar types in #38. The leaf-list codes are `O`, `B/b`,
`S/s`, `I/i`, `L/l`, `F`, and `D`. ROOT independently confirms the leaf class,
width, signedness, branch indexes, and each value. The manifest records integer
boundary values and exact float bits, including both zeros, both infinities and
NaNs with distinct payloads. [ROOT leaf-list reference](https://root.cern/doc/v640/classTTree.html).

The Rust writer test emits one fresh file per target. The verifier opens those
files with ROOT, binds exact C++ addresses, compares the full scalar bit patterns,
and checks the emitted leaf's StreamerInfo against the same producer inventory.
The writer files are temporary. Their hashes and verified metadata are in the
manifest. Routine Rust tests use committed ROOT input and write to memory.

The tests also cover exact type mismatch before append, entry ranges independent
of basket boundaries, owner-budget pressure and retry, retained native views,
and a mutated Boolean byte with its original entry coordinates. The qualified
scope is ordinary independent scalar leaves. The 64-bit integer targets use
`Long64_t` and `ULong64_t`.

```sh
cargo test --locked --test ttree_scalars
python3 tests/fixtures/ttree_scalars/verify.py --check
direnv exec . python3 tests/fixtures/ttree_scalars/verify.py --verify
```

Use `--generate` to replace the producer fixture and manifest, or
`--record-layout` to refresh verification against the committed producer bytes.
