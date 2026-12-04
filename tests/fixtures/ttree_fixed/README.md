# Fixed TTree leaf lists

ROOT 6.40.04 produces an `Int_t[2][3]` matrix, a `Bool_t[1]` array, and a
multi-leaf packet containing `Double_t`, `UInt_t` and `UShort_t[2][2]` in that
order. The packet uses consecutive leaf offsets 0, 8 and 12 and occupies 20
bytes per entry on disk. The producer also writes an independently counted
array that the fixed selection rejects. [ROOT leaf-list reference](https://root.cern/doc/v640/classTTree.html).

The verifier independently opens the committed producer file and six fresh
Rust writer files with ROOT. It compares branch and leaf names, declared
dimensions, native leaf widths and signedness, member offsets, ROOT's decoded
values, and StreamerInfo versions and checksums. It also checks the exact
big-endian row bytes in each indexed basket, including the zlib writer
profile. The manifest records those layouts and payload hashes. ROOT-free
Rust tests use the committed bytes and write to memory.

```sh
cargo test --locked --test ttree_fixed
python3 tests/fixtures/ttree_fixed/verify.py --check
direnv exec . python3 tests/fixtures/ttree_fixed/verify.py --verify
```

Use `--generate` to replace the producer fixture and manifest, or
`--record-layout` to refresh verification against the committed producer file.
