# RNTuple codec fixtures

ROOT 6.40.04 from the repository `flake.lock` produces and reads the same 769
rows in raw, zlib, LZ4, Zstandard, and XZ profiles. Every fixture has three
clusters and two `std::int32_t` columns. The oracle checks both columns for
every row. Each compressed profile contains a compressed header, footer,
three page lists, and 24 checksummed compressed pages. The final short page
of each column uses raw storage with a checksum. The manifest records the
codec settings and hashes for each file and its layout inventory. Each
inventory records envelope extents and the physical column, first entry,
element count, offset, and stored payload size for each page.

The Rust tests check feature-disabled errors, owner-budget pressure and
retry, metadata associations after checksum validation, and compressed page
framing after checksum validation. Each RNTuple compression block must shrink
with its framing included. The projection test traces source reads and checks
that an unselected sealed page is never fetched. The
[writer oracle](../rntuple_write/README.md) independently checks froot's raw
and zlib output with the same ROOT release.

```sh
cargo test --locked --all-features --test rntuple_codecs
cargo test --locked --no-default-features --test rntuple_codecs
python3 tests/fixtures/rntuple_codecs/verify.py check
direnv exec . python3 tests/fixtures/rntuple_codecs/verify.py verify
direnv exec . python3 tests/fixtures/rntuple_codecs/verify.py generate
```
