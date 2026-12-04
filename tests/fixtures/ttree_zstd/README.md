# ROOT Zstandard fixtures

ROOT 6.40.04 wrote both files with compression setting 505. Each contains
compressed TTree metadata, StreamerInfo, and a `TString` with embedded NUL and
non-UTF-8 bytes. ROOT stored the short `tiny` key raw. The `events` tree holds
4,200,128 signed integers with value `i % 16 - 8` at entry `i`. Its second
basket contains two frames and crosses a frame boundary inside one value.

`events.root` uses ROOT's standard Zstandard writer. For
`events-checksummed.root`, the producer redirects ROOT's native compression
call to `ZSTD_compress2` with the frame checksum parameter enabled. ROOT still
writes every key, basket, and outer block header. The verifier reopens both
files through ROOT, reads every value, and inspects the physical frame extents
and checksum flags using ROOT's linked Zstandard library.
[Upstream Zstandard framing and parameters](https://github.com/meta/zstd/blob/v1.5.7/lib/zstd.h)

The Rust tests exercise a corrupted frame checksum, extra bytes after a
complete frame, malformed ROOT lengths, and retry after denied context and
history-buffer allocations. The manifest records the file hashes, physical
frame inventory, ROOT's native version, and the bundled Rust dependency
features. The production decoder's custom allocations include their layout
headers in the file owner's budget.

```sh
python3 tests/fixtures/ttree_zstd/verify.py --check
direnv exec . python3 tests/fixtures/ttree_zstd/verify.py --verify
cargo test --locked --no-default-features --features zstd --test ttree_zstd
cargo test --locked --no-default-features --test ttree_zstd
```

Run `verify.py --generate` in the pinned environment to recreate both fixtures
and update the manifest. The producer uses a fixed internal ROOT filename.
