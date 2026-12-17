# TTree and standalone string values

ROOT 6.40.04 produces ordinary `std::string` and `TString` branches and keys,
plus an ordinary `/C` character-string leaf. The fixture includes empty
values, non-UTF-8 bytes, embedded zeros for the two string classes, and
lengths on both sides of the 255-byte prefix boundary. The `/C` row filled
from an address containing zeros stops at its first zero. Its empty row has
no payload bytes and its metadata records capacity for the in-memory C
terminator. [ROOT character-leaf implementation](https://root.cern/doc/master/TLeafC_8cxx_source.html).

Independent ROOT readback uses explicit string lengths and typed addresses.
The verifier checks native classes, leaf capacity, value bytes, compact
length prefixes, and exact basket offset tables against the source and five
fresh Rust files. The manifest records layouts and hashes. Routine Rust
tests use the committed source file and write to memory.

```sh
cargo test --locked --test ttree_strings
python3 tests/fixtures/ttree_strings/verify.py --check
direnv exec . python3 tests/fixtures/ttree_strings/verify.py --verify
```

Use `--generate` to replace the producer file and manifest, or
`--record-layout` to refresh verification against the committed file.
