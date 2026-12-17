# Compression workspace adapter source audit

Research date: **2026-10-12**. This source audit supports
[Validate compression backends and bounded workspace with a throwaway prototype](https://github.com/denehoffman/froot/issues/19).
Sources are published crate archives previously downloaded to `/tmp` and their
bundled native libraries. No compiler run, runtime measurement, production code,
Cargo change, or Git write was performed by this investigation. Numerical
reservations below are proposed prototype bounds, not new library defaults or
measured allocation totals.

## Fixed miniz workspace on the native target

The investigated combination is `flate2` **1.1.10** with its explicit
`miniz_oxide` backend and `miniz_oxide` **0.9.1**, initially restricted to
**x86_64, 64-bit pointers**. Use the low-level caller-slice `Compress` and
`Decompress` API, not allocating stream/convenience wrappers. The flate2 backend
owns a `Box<CompressorOxide>` or `Box<InflateState>`; counters and wrapper fields
are inline. [flate2 backend source](https://docs.rs/crate/flate2/1.1.10/source/src/ffi/miniz_oxide.rs).

The encoder's complete nested heap inventory is larger than the wrapper's
`size_of`. For the selected native configuration it contains these allocations:

| Node | Requested payload or source-derived bound |
| --- | --- |
| Outer boxed `CompressorOxide` | `size_of::<miniz_oxide::deflate::core::CompressorOxide>()`, publicly reachable |
| Boxed `HuffmanOxide` | Three 3-by-288 arrays of u16/u16/u8: 4,320 payload bytes; an 8 KiB private-layout bound is conservative for this source |
| `ParamsOxide::local_buf` | Boxed `[u8; OUT_BUF_SIZE]`, `OUT_BUF_SIZE = 65,536 * 13 / 10 = 85,196` |
| `HashBuffers::dict` | Boxed `[u8; LZ_DICT_FULL_SIZE]`, `32,768 + 258 = 33,026` |
| `HashBuffers::next` | Boxed `[u16; 32,768]`, 65,536 |
| `HashBuffers::hash` | Boxed `[u16; 32,768]`, 65,536 |

The `HashBuffers` value itself is inline inside `DictOxide`, and native
`LZOxide::codes` is an inline 65,536-byte array inside the outer compressor.
`HuffmanOxide`, `LocalBuf`, and `HashBuffers` arrays have no further heap nodes.
The nested requested payload sum, using the exact array bytes rather than the
conservative Huffman allowance, is **253,614 bytes** plus the outer compressor.
[Compressor/Huffman/Params/Dict layouts](https://docs.rs/crate/miniz_oxide/0.9.1/source/src/deflate/core.rs),
[buffer definitions/default construction](https://docs.rs/crate/miniz_oxide/0.9.1/source/src/deflate/buffer.rs).

A proposed **1 MiB preadmission reservation** has a source-derived conservative
argument, independent of observed allocation totals: guard the public outer
compressor size at no more than 128 KiB, allow 8 KiB for private Huffman storage,
add 85,196 + 33,026 + 65,536 + 65,536 for its other fixed boxes, and allow an
extra 65,536 bytes for a possible old/new conversion overlap of one hash vector.
That subtotal is **454,094 bytes**, below 1 MiB. Guard source/version/features
and target; this is an audited conservative reservation, not exact requested
capacity. The hash boxes are constructed from fixed-length `vec!` values then
converted to boxed arrays; no later resize exists in the investigated slice
compression path. [Default construction](https://docs.rs/crate/miniz_oxide/0.9.1/source/src/deflate/buffer.rs),
[slice compression path](https://docs.rs/crate/miniz_oxide/0.9.1/source/src/deflate/stream.rs).

`InflateState` embeds `DecompressorOxide`, its Huffman tables, and its 32 KiB
dictionary directly. Its slice decoder has no nested heap fields: a public
`size_of::<miniz_oxide::inflate::stream::InflateState>()` provides the requested
size of the sole boxed state. A **256 KiB reservation** is conservative when
guarded by that public type-size check. Creating the state allocates its one
box; native decode and state reset do not introduce further codec heap nodes.
[InflateState layout/reset](https://docs.rs/crate/miniz_oxide/0.9.1/source/src/inflate/stream.rs),
[embedded decompressor tables](https://docs.rs/crate/miniz_oxide/0.9.1/source/src/inflate/core.rs).

Native compressor reset overwrites inline code storage, zeroes existing hash
arrays/local output storage, and overwrites the existing boxed Huffman value;
it preserves its boxes. **Do not generalize to wasm:** there `LZOxide::codes`
is boxed, and reset constructs a new code buffer while the old value still
exists. Cloning either boxed encoder state also duplicates allocations and must
not enter an unaccounted adapter path. [Reset and target-specific LZOxide](https://docs.rs/crate/miniz_oxide/0.9.1/source/src/deflate/core.rs).

Flate2 explicitly enables miniz's `simd` feature. Its Adler dependencies in the
reviewed source family are `adler2` **2.0.1** and `simd-adler32` **0.3.10**;
their checksum execution sources contain scalar/SIMD inline state and no owned
heap allocation path. Freeze the actually resolved versions/features in the
prototype's provenance; backend feature unification can invalidate this audit
by selecting another backend. [flate2 manifest](https://docs.rs/crate/flate2/1.1.10/source/Cargo.toml),
[miniz manifest](https://docs.rs/crate/miniz_oxide/0.9.1/source/Cargo.toml),
[Adler implementation](https://docs.rs/crate/adler2/2.0.1/source/src/lib.rs),
[SIMD Adler source](https://docs.rs/crate/simd-adler32/0.3.10/source/src/).

The reservation must precede context construction and remain held until the
state is destroyed. Compressed input, output slices, wrapper ownership, and any
adapter buffers are additional charges. A scoped allocation observer can verify
construction, processing, reset, and drop against the audited bound, but cannot
turn an unknown backend into a proven bounded one by sampling a few inputs.
Allocator bookkeeping/rounding and process RSS remain outside the existing
[accounting contract](../design/ttree-pipeline.md).

## Zstandard: custom allocator and static-workspace APIs

Investigated versions: `zstd-safe` **8.1.0**, `zstd-sys`
**2.1.1+zstd.1.5.7**, bundled **Zstandard 1.5.7**. `zstd-safe::DCtx` owns a
private raw pointer. Its public `try_create()` either uses C allocation or,
with `with-rust-allocator`, a hardcoded Rust-global allocator. There is no
caller-supplied allocator/context constructor in this reviewed wrapper.
`with-rust-allocator` therefore does not bind allocations to one file's budget.
[Safe-wrapper constructor](https://docs.rs/crate/zstd-safe/8.1.0/source/src/lib.rs),
[hardcoded allocator](https://docs.rs/crate/zstd-safe/8.1.0/source/src/rust_allocator.rs).

The experimental sys bindings expose `ZSTD_customMem` with caller
`customAlloc(opaque, size)` / `customFree(opaque, address)` and
`ZSTD_createDCtx_advanced(customMem)`. Upstream specifies that all allocation/free
operations for the created context use these callbacks. A narrow owned sys
adapter can therefore reserve each allocation **before** invoking its backing
allocator, deny unavailable allocations by returning null, and free the context
through `ZSTD_freeDCtx` while its callback state remains alive. Request size,
alignment padding and adapter bookkeeping must be accounted; callbacks must
never unwind through C. [Published experimental bindings](https://docs.rs/crate/zstd-sys/2.1.1+zstd.1.5.7/source/src/bindings_zstd_experimental.rs),
[bundled custom-allocation contract](https://docs.rs/crate/zstd-sys/2.1.1+zstd.1.5.7/source/zstd/lib/zstd.h).

Alternatively, experimental `ZSTD_estimateDCtxSize()` with
`ZSTD_initStaticDCtx(workspace, size)` supports fixed caller-owned one-shot
decompression workspace. Streaming requires the matching
`ZSTD_estimateDStreamSize(maxWindowSize)` or `..._fromFrame`, not substituting
the one-shot estimator. The pointer must be at least eight-byte aligned and
outlive the context. Upstream promises no resize/malloc for static contexts;
insufficient space produces an error. There is **no context-free call** for
static storage: free the caller's storage itself, not `ZSTD_freeDCtx` on that
pointer. Static decoding excludes legacy support and internally constructed
dictionaries. [Bundled estimate/static API contract](https://docs.rs/crate/zstd-sys/2.1.1+zstd.1.5.7/source/zstd/lib/zstd.h).

These advanced APIs are the upstream **static/experimental API**, not a stable
ABI promise for arbitrary discovered system libzstd. Record the linked library
and symbols; a pinned bundled build can tie the audit to its actual source.
Treat dictionaries, streaming, and legacy options as separately admitted
configurations. Custom callbacks are the more direct way to observe/admit each
native allocation for the initial probe; static workspace is a separate viable
source-supported route, not evidence that an ordinary `DCtx` is fixed-size.
[Experimental API warning and declarations](https://docs.rs/crate/zstd-sys/2.1.1+zstd.1.5.7/source/zstd/lib/zstd.h),
[native build selection](https://docs.rs/crate/zstd-sys/2.1.1+zstd.1.5.7/source/build.rs).

## XZ/liblzma: allocator is reachable below xz2

Investigated versions: `xz2` **0.1.7**, `lzma-sys` **0.1.20**. `xz2::stream::Stream`
keeps `raw: lzma_stream` private, constructs it with zeroed fields, and exposes
no custom-allocator setter or raw-stream constructor in the reviewed source.
Its decoder memory limit is useful but is not an allocation ledger interface.
[xz2 stream source](https://docs.rs/crate/xz2/0.1.7/source/src/stream.rs).

`lzma-sys` publicly exposes `lzma_allocator` with allocation/free/opaque fields
and `lzma_stream::allocator`. A narrow sys adapter can zero-initialize the
stream, attach a stable owned allocator **before** `lzma_stream_decoder`, then
drive `lzma_code` with bounded input/output slices and finish via `lzma_end`.
Callbacks receive `nmemb` and `size`: checked multiplication is necessary even
though the reviewed bundled implementation calls them with `nmemb = 1`.
Initialization failure releases its internal allocations; ordinary/error cleanup
still needs explicit ownership discipline. Do not replace or drop the allocator
while its stream can call it. [Bindings and constants](https://docs.rs/crate/lzma-sys/0.1.20/source/src/lib.rs),
[bundled allocation/lifecycle contract](https://docs.rs/crate/lzma-sys/0.1.20/source/xz-5.2/src/liblzma/api/lzma/base.h),
[actual allocation forwarding](https://docs.rs/crate/lzma-sys/0.1.20/source/xz-5.2/src/liblzma/common/common.c).

This permits checked per-allocation preadmission and cleanup observations
without guessing a complete decoder-size formula. The codec's memory-limit
argument can additionally reject excessive dictionary requirements. Neither
limit includes the input/output/adapter state automatically. A denied native
allocation may happen after bytes have been processed: withhold output
publication, release state, and report the failure according to the existing
owning reader/writer contract. [Decoder initialization/process bindings](https://docs.rs/crate/lzma-sys/0.1.20/source/src/lib.rs),
[bundled stream decoder](https://docs.rs/crate/lzma-sys/0.1.20/source/xz-5.2/src/liblzma/common/stream_decoder.c).

## Bundled XZ library license inventory

The `xz-5.2` directory in `lzma-sys` 0.1.20 is specifically **XZ 5.2.5**, as
declared in its version header. The Rust wrapper declares MIT/Apache-2.0; the
bundled codec is a separate source inventory. Its `COPYING` identifies liblzma
as public-domain code while GPL licenses cover scripts and parts of the build
system, and LGPL getopt can affect command-line tools. The wrapper's build
script compiles selected liblzma C directories and two `tuklib` support files;
it does **not** compile the GPL scripts or command-line/getopt tools.
[Version header](https://docs.rs/crate/lzma-sys/0.1.20/source/xz-5.2/src/liblzma/api/lzma/version.h),
[bundled COPYING](https://docs.rs/crate/lzma-sys/0.1.20/source/xz-5.2/COPYING),
[actual compiled source selection](https://docs.rs/crate/lzma-sys/0.1.20/source/build.rs).

The build script selects **73 C files** in this archive. Seventy-one carry
public-domain headers; `fastpos_table.c` and `price_table.c` are generated tables
whose generators carry public-domain headers. Included liblzma/tuklib support
headers examined carry the library's public-domain declarations, with generated
table headers and a configuration shim relying on their source provenance and
the package's library license statement. This supports
recording the bundled library component separately from the archive's GPL/LGPL
texts; it is not a blanket license claim about a differently linked system
library or every transitive/toolchain component. [Generated fast-position table
generator](https://docs.rs/crate/lzma-sys/0.1.20/source/xz-5.2/src/liblzma/lzma/fastpos_tablegen.c),
[price-table generator](https://docs.rs/crate/lzma-sys/0.1.20/source/xz-5.2/src/liblzma/rangecoder/price_tablegen.c),
[compiled CPU support](https://docs.rs/crate/lzma-sys/0.1.20/source/xz-5.2/src/common/tuklib_cpucores.c),
[compiled memory support](https://docs.rs/crate/lzma-sys/0.1.20/source/xz-5.2/src/common/tuklib_physmem.c).

## Probe implication

### Current liblzma fork as an alternative source profile

A follow-up primary-source check on the same research date found
`liblzma-sys` **0.4.9**, published **2026-09-14**, and high-level `liblzma`
**0.4.8**, published **2026-08-09**. Both declare MIT OR Apache-2.0 and Rust
**1.60**; the high-level wrapper depends on sys `^0.4.8`. Crates.io records five
non-yanked sys releases during 2026, and the fork's source updates the native
library profile. This is concrete maintenance evidence, not a speed/security
ranking or a verified froot minimum compiler. [Sys release metadata](https://crates.io/api/v1/crates/liblzma-sys/0.4.9),
[release history](https://crates.io/api/v1/crates/liblzma-sys),
[high-level manifest](https://docs.rs/crate/liblzma/0.4.8/source/Cargo.toml).

The newer sys archive bundles **XZ 5.8.4**. Its upstream `COPYING` identifies
liblzma as **0BSD**; GPL scripts/build files and possible LGPL command-line
getopt remain separately identified components. The native build script selects
library/support C sources, not these tools/scripts. Record this source/library
license separately from the Rust wrapper declaration rather than copying the
old public-domain XZ 5.2.5 inventory forward. [Bundled version](https://docs.rs/crate/liblzma-sys/0.4.9/source/xz/src/liblzma/api/lzma/version.h),
[bundled license inventory](https://docs.rs/crate/liblzma-sys/0.4.9/source/xz/COPYING),
[build source selection](https://docs.rs/crate/liblzma-sys/0.4.9/source/build.rs).

`static` or `LZMA_API_STATIC` forces the bundled native build. Without that,
non-MSVC builds first discover system liblzma at least **5.8.0** through
pkg-config, falling back to the bundle; `uncheck_liblzma_version` bypasses this
check and should not be mistaken for a verified older-library profile. `cc`
(with its parallel build feature) and pkg-config are build dependencies.
Native codec multithreading itself is disabled unless `parallel` is enabled.
[Build script](https://docs.rs/crate/liblzma-sys/0.4.9/source/build.rs),
[manifest](https://docs.rs/crate/liblzma-sys/0.4.9/source/Cargo.toml).

The crate feature named `bindgen`, enabled by default, selects **checked-in
generated Rust bindings**. Its manifest has no bindgen build dependency, and its
build script does not generate bindings or invoke libclang. Disabling defaults
selects checked-in manual bindings, whose required allocator/stream fields,
`lzma_ret`/`lzma_action` aliases, status constants, and
`lzma_stream_decoder`/`lzma_code`/`lzma_end` signatures match the old interface
for this narrow adapter. The generated binding variant types callbacks as
`unsafe extern "C" fn`, whereas manual bindings use `extern "C" fn`.
The high-level `liblzma::stream::Stream` still keeps its raw stream private:
the per-owner custom allocator route remains a direct sys adapter.
[Feature dispatch](https://docs.rs/crate/liblzma-sys/0.4.9/source/src/lib.rs),
[manual bindings](https://docs.rs/crate/liblzma-sys/0.4.9/source/src/manual.rs),
[generated allocator bindings](https://docs.rs/crate/liblzma-sys/0.4.9/source/src/bindgen.rs),
[high-level stream](https://docs.rs/crate/liblzma/0.4.8/source/src/stream.rs).

For an explicitly bundled comparison profile, the dependency alias can be
`lzma_sys = { package = "liblzma-sys", version = "=0.4.9", default-features = false, features = ["static"] }`.
This is a **candidate configuration**, not an applied dependency or blanket
drop-in-compatibility claim for every old API. Recompile and rerun producer
blocks, corruption, allocation denial, and cleanup before transferring runtime
evidence from the old bundle to this maintained source profile.

The source evidence supports a pinned native miniz static reservation and
private checked sys adapters for established ZSTD/XZ backends. It does not yet
prove their implementation, callback error paths, exact ROOT framing fidelity,
or cleanup under denial. The prototype should observe allocated/requested
capacity, rejection before backing allocation, simultaneous growth and drop,
and successful/corrupt/truncated real producer blocks. Runtime output and
allocation observations must remain distinguished from the source-derived
bounds and API contracts recorded here.

The subsequent [runtime feasibility findings](../design/compression-workspace-feasibility.md)
record qualification of the maintained sys profile with the pinned producer,
allocation refusal/cleanup, and large declarations. This audit remains the
source argument; observed execution is separate evidence.
