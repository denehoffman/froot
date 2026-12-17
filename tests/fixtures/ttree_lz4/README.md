# ROOT LZ4 fixture

ROOT 6.40.04 wrote `events.root` with compression setting 404. The file
contains an LZ4-compressed TTree key, StreamerInfo, and a standalone `TString`
with embedded NUL and non-UTF-8 bytes. ROOT stored the short `tiny` key raw.
The `events` tree holds 4,200,128 signed integers. Entry `i` contains
`i % 16 - 8`. The first basket has 128 entries. The second basket spans two
`L4` blocks, and the first block ends inside a four-byte value.

A nine-byte ROOT header gives the algorithm, LZ4 major version, and two
little-endian 24-bit lengths. The stored block length includes an eight-byte
big-endian XXH64, seeded with zero and computed over the raw LZ4 compressed
bytes. The decoded length covers the entire raw block output.
[Pinned ROOT adapter](https://github.com/root-project/root/blob/v6-40-04/core/lz4/src/ZipLZ4.cxx)

The pinned verifier reopens the file using ROOT and checks every value and
key. It also parses the physical block inventory and compares each checksum
with the native XXH64 implementation used by ROOT. The manifest records
physical positions, decoded lengths, and the fixture hash. Rust integration
tests mutate the header, checksum, and block payload at those positions. They
also check budget refusal and retry, retained batches, and explicit disabled
codec errors.

```sh
python3 tests/fixtures/ttree_lz4/verify.py --check
direnv exec . python3 tests/fixtures/ttree_lz4/verify.py --verify
cargo test --locked --no-default-features --features lz4 --test ttree_lz4
cargo test --locked --no-default-features --test ttree_lz4
```

Run `verify.py --generate` in the pinned environment to recreate the fixture
and update the manifest. The producer uses a fixed internal ROOT filename.
