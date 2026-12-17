# Mixed TTree and RNTuple output

Pinned ROOT 6.40.04 independently reads the coordinated writer's raw and zlib
files. It checks a nested TTree with UserInfo, a standalone string, native
and ROOT-streamed `TVector3` columns, their class versions, and a linked
attribute range. The attribute anchor is reachable from the owner footer and
absent from both directory key lists. A separate file checks a TTree and an
RNTuple with the same literal name in different key cycles.

The Rust tests exercise native, streamed, and linked-attribute reads and writes
under the same owner budget. Releasing a retained TTree batch lets an oversized
RNTuple value be retried under the same limit. The writer tests cover old and
replacement cluster indexes sharing the budget during growth, then finish with
only the storage already reserved. The path tests check that a linked attribute
set is readable after publication and that a cancelled finish leaves the target
absent. The [sparse mixed-width workload](../ttree_large/README.md) checks the
same writer beyond 4 GiB. The [pinned discovery corpus](../rntuple_discovery/README.md)
includes a ROOT-produced file containing both dataset types and a named object.

```sh
cargo test --locked --test mixed_rntuple_writer --test path_writer
direnv exec . python3 tests/fixtures/mixed_rntuple_writer/verify.py verify
```

Use `record` instead of `verify` to refresh the manifest after a reviewed
layout change.
