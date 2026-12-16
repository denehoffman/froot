# froot codec feature qualification

Run the locked matrix on `x86_64-unknown-linux-gnu` from the repository root.
It uses Python 3.11 or newer, Rust and Cargo, a C compiler and assembler, and
the `nm` and `readelf` tools. Populate the Cargo cache first if needed with
`cargo fetch --locked` for the repository and for the external consumer
manifest. The matrix runs offline and requires only the checked-in ROOT files.

```sh
python3 -B tests/fixtures/codec_profiles/matrix.py --report /tmp/froot-codecs.json
```

The `--compile-only` mode is the [MSRV discovery predicate](../../../docs/research/rntuple-linux-qualification.md).
It type-checks the repository and consumer targets with the same feature selections.

The matrix covers the 16 combinations of the four codecs, plus the eight
zlib combinations with `libdeflate` enabled. Each of these 24 profiles runs
the full repository test suite, including doctests, the external consumer
suites, and the four writer examples. The consumer exercises `ByteSource`,
`EventMapping`, `WriterInputMapping`, and
registered encoders and decoders. It checks native RNTuple data with a linked
attribute set and transcodes a ROOT-streamed RNTuple from one registered class
version to another. The matrix checks disabled-codec errors at TTree metadata,
TTree baskets, and RNTuple envelope open, and verifies RNTuple page reads with
the enabled codecs.

Cargo metadata is checked for every set. The empty set resolves `xxhash-rust`
with `xxh3` for required RNTuple checksums. `lz4` adds `xxh64` for required ROOT
LZ4 checksums. The consumer's default run forwards all four codecs and
the `libdeflate` accelerator. The unification run requests only LZ4 on
the direct edge and adds a second edge using ordinary `froot` defaults. The resulting graph enables all four codecs
on one `froot` package, and the consumer uses the same public types through
both edges. Reading and writing are part of the same std library in every
profile. The consumer writes with every enabled codec and verifies that
unavailable codecs fail before writing any bytes.

## Bundled backends and guards

The zlib workspace guard checks the compiled miniz inflate and deflate
state sizes. The native codec guards cover little-endian 64-bit x86 and Arm
on Linux, macOS and Windows. On Linux x86-64, successful compressed fixture reads also
pass the runtime checks for Zstandard `10507` and XZ `50080042`. The runner
checks each consumer test executable for the expected native symbols and
for the absence of dynamic dependencies on `libdeflate`, `libzstd` and `liblzma`.
The froot build script also requires each wrapper's bundled build metadata
before compiling its adapter.

The report records the completed repository profiles, each resolved consumer
graph, archive checksums and declared licenses
for the external consumer's registry packages (including target-conditional
and build dependencies), and the native tools, build environment, and Cargo
link directives. It also records hashes of native build scripts, version
headers, and license texts from the archives named by the consumer lockfile.

| Locked wrapper and build path | Native source audit |
| --- | --- |
| `libdeflate-sys 1.27.1` without `dynamic` | `build.rs` compiles the bundled libdeflate 1.27 sources under `libdeflate/lib`. The native library uses the MIT license in `libdeflate/COPYING`. |
| `zstd-sys 2.1.1+zstd.1.5.7` with `std`, `experimental`, and `vendored` | `build.rs` builds the bundled library under `zstd/lib`; its sources offer BSD-3-Clause via `zstd/LICENSE` and GPLv2 via `zstd/COPYING`. The qualified library uses the BSD-3-Clause option. The runner clears `ZSTD_SYS_USE_PKG_CONFIG` because the build script honors it even with `vendored`. |
| `liblzma-sys 0.4.9` with `static` | `build.rs` selects the bundled XZ 5.8.4 library and skips system discovery. The selected `xz/src/liblzma` sources and supporting `tuklib` C files are covered by `xz/COPYING.0BSD`. The build does not compile the separately licensed CLI helpers or use the bundled Autotools machinery. |

### Zlib workspaces

For reads, the accelerated build uses `libdeflate_alloc_decompressor_ex`.
In the pinned `libdeflate/lib/deflate_decompress.c` this requests one
allocation for the decoder. Its paired callbacks use the 256 KiB layout
charged to the file owner, separately from the encoder. The decoder reuses
that workspace within a record. `libdeflate_zlib_decompress_ex` verifies
Adler-32 in `lib/zlib_decompress.c`. The adapter also requires the exact
input and output lengths so trailing bytes cannot hide behind a valid stream.

For levels 2 through 9 the accelerated writer uses
`libdeflate_alloc_compressor_ex`. In the pinned `libdeflate/lib/deflate_compress.c`
this constructor asks `libdeflate_aligned_malloc` for one region containing
the compressor and its level-specific match finder. The allocation callback
receives the full request, including alignment space. It rejects anything
larger than the 1 MiB reserved by the writer and supplies a single fixed
layout. Each block uses this same region and the caller's output slice.
`libdeflate_free_compressor` returns the original allocation to its paired
callback. Each worker owns its own compressor. The adapter does not set a
process-wide allocator.

Level 1 retains the miniz fast parser. A `zlib` build without `libdeflate`
uses miniz throughout. Both paths keep ROOT framing and raw fallback.
The tests exercise the workspace limit, all nine levels, short output
buffers and serial versus parallel compression. The
[RNTuple writer verifier](../rntuple_write/README.md) checks both encoders
against ROOT. Recheck the allocation path before changing the pinned version.

## ROOT fixture

`payloads.root` contains four one-basket TTrees with identical scalar rows.
`producer.cxx` writes raw TTree keys and raw StreamerInfo, with a different
basket codec on each branch. It independently reopens the file with ROOT and
checks all 2,048 rows per tree. The manifest records the physical record
inventory and file hash. Existing per-codec fixtures cover compressed metadata.

```sh
python3 tests/fixtures/codec_profiles/verify.py
direnv exec . python3 tests/fixtures/codec_profiles/verify.py --verify
```

The first command checks the recorded hash and transport bytes without ROOT.
The second uses the repository's ROOT 6.40.04 shell, independently reads the
checked-in fixture, verifies byte-for-byte reproduction and checks fresh
writer output. Use `--record` only when intentionally replacing the fixture
and manifest.

## Writer readback

`--verify` runs the [Rust writer tests](../../write_compression.rs) and
[ROOT verifier](verify_writers.C) in a temporary directory. Each file contains
a TTree basket and RNTuple page spanning multiple compression blocks, plus
a labeled histogram. ROOT checks the per-file, branch and column compression
settings, the stored sizes, the page checksum flag and all 48,000 values in
each dataset. Settings are 104 (zlib), 401 (fast LZ4), 505 (Zstandard)
and 207 (XZ). The [ROOT compression settings](https://root.cern.ch/doc/v642/structROOT_1_1RCompressionSetting.html)
identify an algorithm and level.

The Rust tests also exercise every supported level, raw fallback, budget
rejection, cancellation and byte-for-byte serial and parallel agreement.
The writer uses the pinned `lz4_flex` safe encoder, the static Zstandard
context API and a fixed allocation arena for the single-call XZ encoder.
The XZ arena covers the raw LZMA2 estimate plus 64 KiB for stream state,
alignment and the single index entry. Exhaustion fails the operation.
