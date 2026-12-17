# ROOT XZ fixture

ROOT 6.40.04 wrote `events.root` with compression setting 204. It contains
compressed TTree metadata, StreamerInfo, and a `TString` with embedded NUL and
non-UTF-8 bytes. ROOT stored the short `tiny` key raw. The tree has 4,200,128
signed integers with value `i % 16 - 8` at entry `i`. Its second basket has two
XZ streams and crosses a stream boundary inside one value.

Each ROOT block starts with `XZ\x00` and two little-endian 24-bit lengths. Its
body is one XZ stream. The pinned producer writes LZMA2 data with CRC32 checks.
The verifier reads every value through ROOT and independently checks stream
completion and extents. The manifest records each stream's physical range,
data check, index, and footer positions and the exact native dependency profile.
[ROOT LZMA adapter](https://github.com/root-project/root/blob/v6-40-04/core/lzma/src/ZipLZMA.c), [XZ file format](https://tukaani.org/xz/xz-file-format.txt)

The Rust tests alter those integrity fields and place extra bytes after a
valid stream. They also exercise liblzma's memory limit and refused native
allocations before and during reading, verify cleanup and retry, and check
behavior with the `lzma` Cargo feature disabled.

```sh
python3 tests/fixtures/ttree_xz/verify.py --check
direnv exec . python3 tests/fixtures/ttree_xz/verify.py --verify
cargo test --locked --no-default-features --features lzma --test ttree_xz
cargo test --locked --no-default-features --test ttree_xz
```

Run `verify.py --generate` in the pinned environment to recreate the fixture
and update the manifest.
