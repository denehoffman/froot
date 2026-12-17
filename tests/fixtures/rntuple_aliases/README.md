# RNTuple aliases and changing representations

ROOT 6.40.04 from the repository `flake.lock` produces and reads `producer.root`.
It writes a scalar alias, a vector projected from one member of a vector of
pairs, a cardinality projection, and a string alias. Eighteen entries span
three clusters. The producer switches between direct and split integer columns
and between Index32 and SplitIndex64. The middle cluster's active Char column
has zero elements. A separate field changes between Real16 and Real32.
[ROOT binary format](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

The C++ oracle checks the values and inventories the projected field IDs,
shared columns, and active and suppressed representations. The Rust tests
cover unsupported active encodings and reject unrelated alias references,
incorrect collection paths, and partially suppressed representations. ROOT
can timestamp key headers during regeneration.

```sh
cargo test --locked --no-default-features --test rntuple_aliases
python3 tests/fixtures/rntuple_aliases/verify.py --check
direnv exec . python3 tests/fixtures/rntuple_aliases/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_aliases/verify.py --generate
```
