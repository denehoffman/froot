# Shared RNTuple page locators

ROOT 6.40.04 from the repository `flake.lock` writes 128 raw rows with
same-page merging enabled. The two integer fields of `shared` have four
logical pages that refer to one checksummed sealed extent. The pinned ROOT
oracle verifies every row, the exact merged locators, the Real16 encoding
in the nested field `mixed._1`, and the projected fields `shared_alias`
and `mixed_alias`. [Pinned ROOT page merging implementation](https://root.cern/doc/v640/RPageStorage_8cxx_source.html#l01099)

The Rust integration tests trace physical reads while materializing both
members of `shared` and check that the retained batch keeps its charge after
the file and reader are dropped. The tests edit checksummed page-list
metadata to exercise partial overlaps across entry windows, incompatible
declarations of one extent, oversized locators, and unsupported mandatory
cluster structure. Extent validation inspects the selected columns in each
visited cluster without fetching pages outside the projection's value range.
Independent supported fields remain readable when an unsupported nested
encoding prevents reading its enclosing field and dependent aliases.

```sh
cargo test --locked --no-default-features --test rntuple_shared
python3 tests/fixtures/rntuple_shared/verify.py check
direnv exec . python3 tests/fixtures/rntuple_shared/verify.py verify
direnv exec . python3 tests/fixtures/rntuple_shared/verify.py generate
```
