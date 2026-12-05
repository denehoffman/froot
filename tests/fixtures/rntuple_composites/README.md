# Native RNTuple records and sequences

ROOT 6.40.04 from the repository `flake.lock` generates and reads `producer.root`.
It contains a native pair, `std::vector<std::vector<std::pair<...>>>`, and a vector
of fixed-size arrays. Fifteen entries span three clusters. The middle cluster
has no child elements for the nested vector. The other clusters include empty
and nonempty inner vectors and different child and page counts on each axis.
The array vector uses Index32 in the producer. The Rust writer uses Index64 for
all sequences. [ROOT binary format](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

The C++ reader checks every value in both the producer and fresh froot output.
The manifest records field roles and parents, encodings, cluster column
extents, and page-inventory and file fingerprints.

```sh
cargo test --locked --no-default-features --test rntuple_composites
python3 tests/fixtures/rntuple_composites/verify.py --check
direnv exec . python3 tests/fixtures/rntuple_composites/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_composites/verify.py --generate
```
