# TTree primitive vectors

ROOT 6.40.04 produces ordinary objectwise TTree branches and standalone vector
keys for Boolean, signed and unsigned integer widths from 8 through 64 bits,
and both floating-point widths. The producer supplies vector branches with
requested split levels 0 and 99. Both requests store a single
`TBranchElement` with one `TLeafElement`. The compiled Linux dictionary uses
`vector<char>` for the signed 8-bit family. A generated record dictionary also
holds an embedded `vector<int>`. [ROOT TTree reference](https://root.cern.ch/doc/v640/classTTree.html).

The verifier opens the pinned fixture and fresh Rust files with ROOT, binds
each exact C++ vector type, and checks ordering, changing and empty lengths,
integer boundaries, float bit patterns, and emitted metadata. It checks the
counted version-10 frames and offset tables in the baskets, and the bare
count-plus-values bodies in standalone keys. The manifest records writer file
and payload hashes. The schema skim test copies all 22 branches through
`create_tree`. ROOT binds each of the eleven vector types in the same
output tree and verifies the contents and dictionary versions.

```sh
cargo test --locked --test ttree_vectors
python3 tests/fixtures/ttree_vectors/verify.py --check
direnv exec . python3 tests/fixtures/ttree_vectors/verify.py --verify
```

Use `--generate` to replace the producer fixture and manifest or
`--record-layout` to refresh verification against the committed fixture.
