# Initial compression and checksum dependency facts

Research date: **2026-10-12**. This is a source-reviewed shortlist for
[Define initial crate features, dependencies, toolchain, and platform support](https://github.com/denehoffman/froot/issues/18),
not a dependency selection or a compatibility claim. No Cargo edits, compiler
installation, codec execution, allocation measurements, or ROOT interoperability
tests were performed. Published crate archives and pinned ROOT sources were
inspected in `/tmp`; no source archive belongs to the runtime crate.

The existing [TTree compatibility](../design/milestone-one-compatibility.md) and
[RNTuple milestone](../design/rntuple-milestone.md) require raw, zlib, LZ4, ZSTD,
and LZMA reading, initially raw/zlib writing. The user clarified that Rust
implementations are preferred, but an established C-backed compression/checksum
library is eligible when it is the better-developed option. ROOT-format logic
stays in Rust; CERN ROOT remains a producer/readback tool, not a runtime dependency.

## ROOT framing is the adapter's responsibility

ROOT 6.40.04 compressed blocks carry a nine-byte ROOT header: two algorithm
identifier bytes, a method/version byte, a little-endian 24-bit compressed size,
and a little-endian 24-bit uncompressed size. This wrapper is not supplied by a
generic codec crate. Zlib uses `ZL`, method 8, and a zlib stream produced with
`deflateInit`, not gzip or bare DEFLATE. [Pinned ROOT RZip.cxx](https://github.com/root-project/root/blob/v6-40-04/core/zip/src/RZip.cxx#L179-L244).

LZ4 uses `L4` and an additional eight-byte canonical XXH64 checksum, seed zero,
over the compressed raw LZ4 block. The ROOT compressed-size field includes those
eight checksum bytes; canonical checksum bytes are big-endian. Use raw-block
decoding after verifying/removing that checksum, not an LZ4 frame decoder or a
Rust convenience format that prepends a four-byte output size. [Pinned ROOT LZ4
adapter](https://github.com/root-project/root/blob/v6-40-04/core/lz4/src/ZipLZ4.cxx#L63-L123),
[XXH64 canonical format](https://github.com/Cyan4973/xxHash/blob/v0.8.3/xxhash.h#L1811-L1848).

The ROOT algorithm called LZMA uses `XZ`, method zero, wrapping an **XZ stream**
with an LZMA2 filter and CRC32 integrity checks in the pinned writer. A `.lzma`
LZMA1 reader is the wrong transport. ZSTD uses `ZS`, method/version 1, wrapping
the ordinary Zstandard frame emitted by `ZSTD_compressCCtx`. [Pinned LZMA
adapter](https://github.com/root-project/root/blob/v6-40-04/core/lzma/src/ZipLZMA.c#L26-L125),
[pinned ZSTD adapter](https://github.com/root-project/root/blob/v6-40-04/core/zstd/src/ZipZSTD.cxx#L25-L82).

RNTuple additionally uses XXH3-64 for anchor fields, uncompressed metadata
envelopes, and optional sealed-page integrity. Its checksum coverage and byte
order are format-specific, distinct from the LZ4 XXH64 wrapper; verify integrity
before publishing values. [Pinned anchor](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/src/RNTuple.cxx#L27-L52),
[envelope checksum](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/src/RNTupleSerialize.cxx#L581-L605),
[sealed-page verification](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/src/RPageStorage.cxx#L85-L110).

## Versioned Rust implementation candidates

These are the latest non-yanked versions returned by the primary crates.io API
on the research date. Declared `rust-version` is not a tested froot MSRV; the
resolved transitive graph and chosen feature combinations still require checks.
In particular, `ruzstd` 0.9.1 and `lzma-rust2` 0.22.0 were published on
2026-10-11: availability does not establish stability for this application.
[ruzstd release metadata](https://crates.io/api/v1/crates/ruzstd/0.9.1),
[lzma-rust2 release metadata](https://crates.io/api/v1/crates/lzma-rust2/0.22.0).

| Requirement | Candidate and declared license/MSRV | Relevant API and feature selection to investigate |
| --- | --- | --- |
| Zlib read/write | `flate2` **1.1.10**, MIT OR Apache-2.0, Rust **1.67.0** | `Decompress::new(true)` / `Compress::new(level, true)` use caller-provided slices and expose totals/status. Explicit `default-features = false, features = ["miniz_oxide"]` selects that Rust backend; `zlib-rs` selects another Rust backend. [Manifest](https://docs.rs/crate/flate2/1.1.10/source/Cargo.toml), [buffer API](https://docs.rs/flate2/1.1.10/flate2/struct.Decompress.html). |
| LZ4 read | `lz4_flex` **0.14.0**, MIT, Rust **1.81** | `block::decompress_into(input, output)` accepts a caller-allocated output slice and returns the produced length. Disable defaults; investigate `safe-decode` plus `checked-decode`, avoiding unused frame/alloc convenience APIs. [Manifest](https://docs.rs/crate/lz4_flex/0.14.0/source/Cargo.toml), [raw-block source](https://docs.rs/crate/lz4_flex/0.14.0/source/src/block/decompress_safe.rs). |
| ZSTD read | `ruzstd` **0.9.1**, MIT, Rust **1.87** | `FrameDecoder` supports bounded block processing, collection into a supplied writer, and an explicit maximum declared window. Keep `std` and `hash`; `hash` supplies the frame checksum calculation. [Manifest](https://docs.rs/crate/ruzstd/0.9.1/source/Cargo.toml), [decoder source](https://docs.rs/crate/ruzstd/0.9.1/source/src/decoding/frame_decoder.rs). |
| XZ/LZMA2 read | `lzma-rust2` **0.22.0**, Apache-2.0, Rust **1.85** | `XzReader::new_mem_limit` or sans-I/O `XzStream::new_mem_limit` / `process`. Investigate `default-features = false, features = ["std", "xz"]`; omit encoder, LZIP, and optimization features when unused. `xz` enables `sha2`, including for possible XZ SHA256 checks. [Manifest](https://docs.rs/crate/lzma-rust2/0.22.0/source/Cargo.toml), [reader/stream source](https://docs.rs/crate/lzma-rust2/0.22.0/source/src/xz/reader.rs). |
| XXH64 / XXH3-64 | `xxhash-rust` **0.8.19**, BSL-1.0, no `rust-version` declaration | Explicit `xxh64` and `xxh3` features expose the required algorithms; this crate has no normal dependencies in its published manifest. ROOT framing determines seed, coverage, and serialization. [Manifest](https://docs.rs/crate/xxhash-rust/0.8.19/source/Cargo.toml), [XXH3 API](https://docs.rs/xxhash-rust/0.8.19/xxhash_rust/xxh3/fn.xxh3_64.html). |

`flate2` 1.1.10 depends on `miniz_oxide` 0.9.x with its `simd` feature when that
backend is selected. `miniz_oxide` **0.9.1** declares MIT OR Zlib OR Apache-2.0
and no `rust-version`; optional SIMD paths are separate from the question of C
linkage. `flate2`'s `zlib-rs` path disables that dependency's defaults and enables
`rust-allocator`; `zlib-rs` **0.6.0** declares Zlib and Rust **1.75**. Do not infer
the active backend merely from `flate2`'s name or defaults: Cargo feature
unification can activate a native backend through another dependency.
[flate2 manifest](https://docs.rs/crate/flate2/1.1.10/source/Cargo.toml),
[miniz manifest](https://docs.rs/crate/miniz_oxide/0.9.1/source/Cargo.toml),
[zlib-rs manifest](https://docs.rs/crate/zlib-rs/0.6.0/source/Cargo.toml),
[backend precedence](https://docs.rs/flate2/1.1.10/flate2/#ambiguous-feature-selection).

## Eligible native-backed alternatives

`zstd` **0.14.2** (BSD-3-Clause, declared Rust **1.64**) depends on `zstd-safe`
**8.1.0**, which depends on `zstd-sys` **2.1.1**. This is a Rust interface to the
C Zstandard implementation, not a pure Rust codec. Disabling defaults removes
optional legacy/array/dictionary-builder features, **not the native codec**;
`with-rust-allocator` likewise changes allocation integration, not implementation
language. Its established libzstd route is eligible under the user's clarification.
Vendored versus discovered system-library linkage and platform build requirements
must be recorded for the final selection. [zstd manifest](https://docs.rs/crate/zstd/0.14.2/source/Cargo.toml),
[zstd-safe manifest](https://docs.rs/crate/zstd-safe/8.1.0/source/Cargo.toml).

The inspected native source release is `zstd-sys` **2.1.1+zstd.1.5.7**
(BSD-3-Clause, declared Rust 1.64). Its build dependencies include `cc` and
`pkg-config`; the ordinary path compiles bundled C. The `pkg-config` feature or
`ZSTD_SYS_USE_PKG_CONFIG` selects system-library discovery. `bindgen` is optional,
so a no-bindgen profile does not inherently require libclang. Build dependencies
may still compile as Rust crates when a system codec is used.
[manifest](https://docs.rs/crate/zstd-sys/2.1.1+zstd.1.5.7/source/Cargo.toml),
[build script](https://docs.rs/crate/zstd-sys/2.1.1+zstd.1.5.7/source/build.rs).

`xz2` **0.1.7** (MIT/Apache-2.0, no declared `rust-version`) depends on
`lzma-sys` and exposes liblzma's XZ stream decoder with a memory-limit argument.
Its `static` feature asks `lzma-sys` for static linkage; it does not replace C
with Rust. It is an eligible liblzma alternative, though this wrapper's latest
published release is dated 2022-06-06; source/build/API suitability should be
reviewed rather than deciding maturity from a version number alone.
[manifest](https://docs.rs/crate/xz2/0.1.7/source/Cargo.toml),
[stream decoder source](https://docs.rs/crate/xz2/0.1.7/source/src/stream.rs),
[release metadata](https://crates.io/api/v1/crates/xz2/0.1.7).

The inspected `lzma-sys` **0.1.20** wrapper declares MIT/Apache-2.0 and no MSRV;
its `cc` and `pkg-config` build dependencies are mandatory. The ordinary path
tries a system `liblzma` on non-MSVC platforms, then compiles bundled static C
when unavailable; `static` or `LZMA_API_STATIC` selects the bundled build.
The upstream bundled codec's license inventory must be audited separately from
these Rust wrapper license declarations.
[manifest](https://docs.rs/crate/lzma-sys/0.1.20/source/Cargo.toml),
[build script](https://docs.rs/crate/lzma-sys/0.1.20/source/build.rs).

`flate2` also offers native `zlib`/`zlib-ng` paths. The backend choice can be made
independently per codec; permitting C-backed ZSTD does not require switching
zlib, LZ4, or hashes to C. Pure Rust availability is therefore feasible at the
API/format level, but it is not by itself a reason to select a weaker or less
suited implementation. [flate2 backend definitions](https://docs.rs/crate/flate2/1.1.10/source/Cargo.toml).

## Output bounds do not prove the memory contract

- **Zlib:** caller slices bound output, but `flate2`'s miniz implementation owns
  a boxed `InflateState` or boxed `CompressorOxide`; the latter itself contains a
  boxed Huffman state. A wrapper's `size_of` misses nested allocations. The
  versioned state layout offers a possible audited reservation, requiring a
  capacity/creation/reset/drop probe. [flate2 miniz backend](https://docs.rs/crate/flate2/1.1.10/source/src/ffi/miniz_oxide.rs),
  [miniz compressor layout](https://docs.rs/crate/miniz_oxide/0.9.1/source/src/deflate/core.rs).
- **LZ4:** the slice-to-slice block decoder is promising because its path does
  not create an owned output or a stream history allocation. Still admit and
  charge compressed input plus output before calling it, validate exact output
  length, and verify the ROOT checksum. This is source evidence, not measured
  froot accounting. [block decoder source](https://docs.rs/crate/lz4_flex/0.14.0/source/src/block/decompress_safe.rs).
- **Rust ZSTD:** the maximum window is only one component. Private scratch
  stores literals, sequences, compressed-block content, entropy tables, and
  output/history buffers; reset clears several vectors without releasing their
  capacities. `StreamingDecoder::read` collects output but does not compare the
  stored frame checksum against the calculated one. An adapter using this path
  must explicitly compare them when present. [scratch source](https://docs.rs/crate/ruzstd/0.9.1/source/src/decoding/scratch.rs),
  [streaming decoder source](https://docs.rs/crate/ruzstd/0.9.1/source/src/decoding/streaming_decoder.rs),
  [checksum accessors](https://docs.rs/crate/ruzstd/0.9.1/source/src/decoding/frame_decoder.rs).
- **Rust XZ:** the reader limit checks the dictionary and estimated LZMA2
  overhead before allocation. It is not an allocation-ledger API. The sans-I/O
  stream also owns accumulating/index/filter vectors; accounted workspace and
  growth must include them. Complete the stream, index, footer, and checksum
  validation after producing the expected output, rather than stopping as soon
  as an output slice is full. [XZ reader/stream source](https://docs.rs/crate/lzma-rust2/0.22.0/source/src/xz/reader.rs).
- **Native ZSTD/XZ:** libzstd wrapper contexts provide current `sizeof`, and
  liblzma's stream API accepts a decoder memory limit. Current size observations
  and library limits do not themselves reserve froot's total before native
  allocation. FFI allocations still belong in the accounting contract; investigate
  admission bounds, allocator integration, transient overlap, and release.
  [zstd-safe context size and allocation source](https://docs.rs/crate/zstd-safe/8.1.0/source/src/lib.rs),
  [xz2 memory-limit source](https://docs.rs/crate/xz2/0.1.7/source/src/stream.rs).

## Evidence needed before selection or a compatibility claim

**Research recommendation, pending human selection:** begin comparison with
`flate2` using an explicit Rust backend, `lz4_flex` raw blocks, `zstd`/`zstd-safe`
using established libzstd, `xz2` using established liblzma subject to reviewing
its wrapper/build suitability, and `xxhash-rust`. Keep `ruzstd` and `lzma-rust2`
as evaluated Rust alternatives. This judgment follows the user's preference for
established implementations and preserves Rust where the source-reviewed APIs
are straightforward; it is not a measured maturity, security, or speed ranking.

The candidate set supports the required algorithms without changing the logical
model. The unresolved choice is **which concrete backend can meet both fixture
fidelity and the shared hard-budget contract with an auditable adapter**. A
focused subsequent probe should use actual pinned ROOT blocks for every required
reader codec and ROOT readback for zlib output; exercise incompressible data,
multi-block inputs, truncation, inconsistent lengths, corrupt checksums, large
declared windows/dictionaries, and retained/reused state. Bound exact input
consumption and output, and account overlapping old/new allocations and reset
capacity, not just final lengths. These requirements follow the existing
[pipeline contract](../design/ttree-pipeline.md), rather than a new backend policy.

Before pinning dependencies, inspect the complete resolved feature graph for
native linkage, licenses, compiler/target support, backend feature unification,
and maintained upstream/API suitability. Declared MSRVs and a source review
cannot replace compiling the selected profiles on the promised minimum compiler.
No throughput ranking, fully bounded codec workspace, or final dependency/MSRV
choice is established by this note.
