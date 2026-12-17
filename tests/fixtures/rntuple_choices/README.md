# Native RNTuple optionals and variants

ROOT 6.40.04 from the repository `flake.lock` produces `producer.root`. It stores
an optional `int32_t` and a variant of `int32_t` and `double`. Fifteen entries
span three clusters with small pages. The optional contains mixed presence and
an all-absent cluster. Variant alternatives alternate and the double values
include signed zero and NaN payloads. The producer's optional index uses Index32.
The Rust writer uses Index64. [ROOT binary format](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

The C++ oracle verifies the typed optional and every active variant value in
both files. It reads Switch columns through ROOT to confirm independent case
ordinals, cluster-local indexes, and the canonical zero-tag and zero-index rows
in froot output. The manifest fingerprints the files, field and column
descriptions, switch values, and page inventories.

```sh
cargo test --locked --no-default-features --test rntuple_choices
python3 tests/fixtures/rntuple_choices/verify.py --check
direnv exec . python3 tests/fixtures/rntuple_choices/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_choices/verify.py --generate
```
