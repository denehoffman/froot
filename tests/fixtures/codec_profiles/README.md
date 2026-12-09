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

The sixteen explicit feature sets run the full repository test suite, including
doctests, the external consumer suites, and the four writer examples. The
consumer exercises `ByteSource`, `EventMapping`, `WriterInputMapping`, and
registered encoders and decoders. It checks native RNTuple data with a linked
attribute set and transcodes a ROOT-streamed RNTuple from one registered class
version to another. The matrix checks disabled-codec errors at TTree metadata,
TTree baskets, and RNTuple envelope open, and verifies RNTuple page reads with
the enabled codecs.

Cargo metadata is checked for every set. The empty set resolves `xxhash-rust`
with `xxh3` for required RNTuple checksums. `lz4` adds `xxh64` for required ROOT
LZ4 checksums. The consumer's default run forwards all four codecs. The
unification run requests only LZ4 on the direct edge and adds a second edge
using ordinary `froot` defaults. The resulting graph enables all four codecs
on one `froot` package, and the consumer uses the same public types through
both edges. Reading and writing are part of the same std library in every
profile. The public writer exposes raw and zlib output.

## Bundled backends and guards

The x86-64, 64-bit zlib workspace guard checks the compiled miniz inflate and
deflate state sizes. The native decoder workspace guards require x86-64, 64-bit
Linux GNU. On the qualified target, successful compressed fixture reads also
pass the runtime checks for Zstandard `10507` and XZ `50080042`. The runner
checks each consumer test executable for the expected native version symbols
and for the absence of dynamic dependencies on `libzstd` and `liblzma`.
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
| `zstd-sys 2.1.1+zstd.1.5.7` with `std`, `experimental`, and `vendored` | `build.rs` builds the bundled library under `zstd/lib`; its sources offer BSD-3-Clause via `zstd/LICENSE` and GPLv2 via `zstd/COPYING`. The qualified library uses the BSD-3-Clause option. The runner clears `ZSTD_SYS_USE_PKG_CONFIG` because the build script honors it even with `vendored`. |
| `liblzma-sys 0.4.9` with `static` | `build.rs` selects the bundled XZ 5.8.4 library and skips system discovery. The selected `xz/src/liblzma` sources and supporting `tuklib` C files are covered by `xz/COPYING.0BSD`. The build does not compile the separately licensed CLI helpers or use the bundled Autotools machinery. |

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
checked-in fixture, and verifies byte-for-byte reproduction. Use `--record`
only when intentionally replacing the fixture and manifest.
