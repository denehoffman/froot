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

`pressure.root` has two clusters with a nested pair of byte strings and fixed
array vectors beside an oversized vector payload. ROOT checks all values and
records that the first large payload page stores 16 KiB. Rust reads the small
members across the cluster boundary under a tighter limit, then checks that
an oversized required page and caller-retained batches leave the cursor at
the first unpublished entry.

```sh
cargo test --locked --no-default-features --test rntuple_composites
cargo test --locked --no-default-features --test rntuple_projection
python3 tests/fixtures/rntuple_composites/verify.py --check
direnv exec . python3 tests/fixtures/rntuple_composites/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_composites/verify.py --generate
```
