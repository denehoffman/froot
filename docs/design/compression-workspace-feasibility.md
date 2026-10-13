# Compression framing and workspace feasibility

Decision ticket: [Validate compression backends and bounded workspace with a throwaway prototype](https://github.com/denehoffman/froot/issues/19).

The runnable probe completed on 2026-10-12. The user approved the verdict,
documents, capture and their commit/push on 2026-10-13. The canonical decision is
the [resolution comment](https://github.com/denehoffman/froot/issues/19#issuecomment-6139692647).
This document records evidence and the selected initial backend profile; it adds
no production code or dependencies to froot.

## Verdict

The required compression families are feasible within the shared accounting
design. Keep flate2/miniz for zlib, lz4_flex for raw LZ4 blocks, and xxhash-rust
for hashes. Use narrow private allocator-aware adapters over bundled native
sys crates for Zstandard and XZ. The ordinary zstd-safe/xz2 interfaces do not
expose the required per-owner allocator route; accepting native codecs does not
mean accepting unaccounted native allocation.

Prefer the maintained `liblzma-sys` fork with its newer XZ bundle over the
original xz2/lzma-sys shortlist. Both old and new bindings were exercised; the
final locked run uses liblzma-sys 0.4.9 and XZ 5.8.4. This changes an internal
adapter/dependency choice, not the public codec or structural vocabulary.

| Intended adapter | Qualified prototype profile |
| --- | --- |
| Zlib read/write | flate2 1.1.10 with explicit miniz_oxide backend; miniz_oxide 0.9.1 with its resolved allocation/SIMD checksum features |
| LZ4 read | lz4_flex 0.14.0, defaults disabled, safe-decode and checked-decode; raw ROOT blocks rather than an LZ4 frame convenience format |
| Zstandard read | zstd-sys 2.1.1+zstd.1.5.7, defaults disabled, std/experimental; bundled Zstandard 1.5.7 with custom allocation callbacks |
| XZ/LZMA2 read | liblzma-sys 0.4.9, defaults disabled, static; bundled XZ 5.8.4, manual bindings and custom allocation callbacks |
| Hashes | xxhash-rust 0.8.19 with xxh64/xxh3; actual LZ4 checksums and official empty-input vectors |

These are the versions tied to this audit and capture, not a requirement to
ignore later upstream updates. Requalify source/build/features/workspace when
updating. A production implementation must encapsulate the FFI ownership and
allocation protocol; the prototype's single-threaded observer/ledger is not
copied into the runtime crate as an allocator framework.

## Reproducible execution

Local throwaway assets are in `docs/prototypes/compression-workspace/`.
The [primary-source capture](https://github.com/denehoffman/froot/tree/a334fcbc2e569c44380931f76087d8553f1a791f/docs/prototypes/compression-workspace)
is on `codex/prototype-compression-workspace`, kept out of development.
Check out that capture or use the retained local copies, then run from the
repository root:

```sh
rtk proxy direnv exec . python3 docs/prototypes/compression-workspace/run.py
```

The driver creates ROOT blocks, runs the Rust probe with locked dependencies,
checks readback, and records observed output, dependency features/licenses and
fixture SHA256 hashes. Build products are disposable. The self-contained HTML
walkthrough models admission and retained ownership; it does not decode bytes.
Its two script blocks compile and its guided model transitions were executed
with Node. Browser rendering was not verified.

Verified environment: pinned ROOT 6.40.04, rustc 1.98.1, Cargo reporting 1.98.0,
x86_64-unknown-linux-gnu, pinned nixpkgs
`6510408d147d8c5e6d76043e899e9251756f6a75` and GCC 16.2.0. The Rust executable's
dynamic dependency inspection showed libc/libgcc and no CERN ROOT, libzstd or
liblzma shared libraries; the native codecs were bundled into the executable.
The separate C++ producer/oracle links ROOT. No minimum compiler is claimed;
cargo-msrv remains the accepted discovery/verification route for the implemented
release profile.

## Framing and independent evidence

Pinned ROOT produced three 131,072-byte payload profiles: repeated data, mixed
data, and deterministic incompressible bytes. For each, its compression routines
produced four 32,768-byte blocks for zlib, LZ4, Zstandard and XZ. Rust decoded all
48 compressed blocks and three uncompressed units exactly. Direct ROOT codec
production can yield a compressed representation larger than its input; this
is valid block evidence, not a claim about ROOT's file-writer compression choices.

The adapters validate nine-byte ROOT headers, algorithm/method identity, checked
body/output extents, complete unit coverage, and exact output lengths. Zlib
requires StreamEnd, full input consumption and Adler integrity; XZ requires
stream/index/footer completion and integrity, not merely a full output slice.
Zstandard requires a complete single frame, exact input consumption, and frame
checksums when present. LZ4 verifies the canonical big-endian XXH64 over compressed
bytes before raw-block decode; its checked decoder processes the supplied block.

Rust emitted four ROOT-framed zlib blocks. Pinned ROOT independently decoded all
131,072 bytes exactly. Additional native-produced/transformed cases were also
read back exactly by ROOT: an explicitly checksummed Zstandard frame, a valid
128 MiB declared Zstandard window, and four valid XZ blocks with 64 MiB declared
LZMA2 dictionaries. The enlarged frames retain their values; XZ block-header
checksums were recomputed after the dictionary declaration changed.

The runnable walkthrough rejects 20 ordinary mutations: truncation, inconsistent
output lengths, wrong methods, corrupt tails/checksums and overlong bodies for
each compressed family. It additionally rejects an invalid LZ4 tail with a
correct recomputed block checksum, and deliberate corruption of the explicit
Zstandard frame checksum. Previously published retained output survives
later failures; failed operations publish no new output and release their state.
This is diagnostic evidence, not a complete adversarial or compatibility corpus.

## Allocation admission and observed ownership

### Zlib

The [source audit](../research/compression-workspace-audit.md) inventories all
miniz boxes, including nested Huffman, local, dictionary and hash buffers.
The prototype reserves **1 MiB for an encoder** and **256 KiB for a decoder**
before construction, with pinned native target/source/features and public
type-size guards. The guards plus private-layout source bounds establish a
conservative admission argument; observed peaks do not replace that audit.

Scoped global-allocation instrumentation observed **319,326 bytes** of requested
encoder layouts and **43,296 bytes** for a decoder. Creation, native reset,
slice execution and drop stayed within the reservations, with no retained
observer allocations afterward. The instrumentation is not a production global
allocator requirement and does not extend the audit to wasm or changed backends.

### Native codecs

Zstandard's advanced custom-memory constructor and liblzma's allocator field bind
each native request to the same owner controller as the input/output storage.
Callbacks check sizes and admit the request **before** calling the backing
allocator. A 16-byte aligned prefix retains its charged layout; freeing returns
that charge. Old/live allocations remain charged while another request arrives.
Callback state stays alive through context destruction; callbacks do not unwind
through C. Library/OS allocation failure remains an error rather than a guarantee
that every admitted request succeeds.

The final probe uses 1,024-byte output slices for native decoding so it exercises
history/dictionary storage rather than relying only on complete-output-buffer
optimizations. Zstandard reuses a context across four blocks, then also exercises
growth, a checksum error, reset and successful reuse. XZ completes and ends each
stream and frees all allocations. Large declarations are additionally checked
against the probe's explicit window/memory bounds; these checks and callback
accounting are separate mechanisms.

| Case | Peak admitted/charged bytes | Additional observation |
| --- | ---: | --- |
| Repeated zlib unit | 393,773 | Includes source, output and conservative decoder reservation |
| Repeated LZ4 unit | 131,800 | Source/output slices; no retained decoder heap |
| Repeated Zstandard unit | 292,844 | Native peak 161,544; context/history reuse |
| Repeated XZ unit | 175,828 | Native peak 43,936; four complete stream lifecycles |
| Rust zlib encoding | 1,458,176 | Source/output capacity plus conservative encoder reservation |
| 128 MiB Zstandard window | 134,838,160 | Accepted with 256 MiB budget; refused with 32 MiB |
| 64 MiB XZ dictionary | 67,276,500 | Accepted with 96 MiB budget; refused with 32 MiB |

A 160,000-byte controller refuses zlib workspace before state construction and
actually denies native allocation for Zstandard and XZ. Their denied requests
are not allocated; error cleanup returns charged/native live storage to zero.
LZ4's same small unit fits. The larger declarations are refused at library
window/memory checks in the 32 MiB cases, with their already-created state freed.

### Retained output

With a 410,000-byte controller, one retained zlib output fits but prevents a
second output plus workspace from being admitted. An independent controller
can decode; dropping retained output allows explicit retry. Releasing the
original owner controller does not drop the retained output's charge; its last
storage release drops the remaining controller ownership. Shared-file scheduling,
blocking waits and worker threads are not implemented by these demonstrations.

## Build, license and maintenance evidence

The locked dependency feature graph selects bundled native sources: Zstandard
uses experimental/std without pkg-config/bindgen/legacy defaults; liblzma-sys
uses static with default bindings features disabled. The driver clears
`ZSTD_SYS_USE_PKG_CONFIG`; inspect relevant native build configuration when
reproducing/updating. Native compilation uses the existing C toolchain; a C++
compiler and ROOT are needed only for this producer/readback workflow.

Cargo metadata records the exact package license declarations for the complete
locked graph, including build and target-conditional dependencies. Selected
runtime wrappers are permissively licensed: flate2 MIT/Apache-2.0, lz4_flex MIT,
miniz MIT/Zlib/Apache-2.0, liblzma-sys MIT/Apache-2.0, xxhash-rust BSL-1.0,
zstd-sys BSD-3-Clause. Native Zstandard is BSD-3-Clause and the selected XZ 5.8.4
library is 0BSD. The audit distinguishes compiled library sources from bundled
command-line/build tools; package metadata alone is not the native license proof.

The maintained liblzma fork has recent published releases and a newer native
bundle, and its manual allocator/stream API compiled against this probe. The
old xz2/lzma-sys candidate was a comparison rather than the final capture profile.
This is concrete source/build evidence, not a universal reliability or speed
ranking. The exact complete lock/features/provenance are captured with the probe.

## Evidence limits and implementation obligations

- These are compression units generated/verified by ROOT routines, not a Rust
  TTree or RNTuple reader/writer, nor a file-level acceptance corpus.
- Accounting covers represented source/output capacity, codec reservations,
  native requested layouts/prefixes and native context controls. Driver/controller
  scaffolding, caller fixture production, and expected-value comparisons remain
  outside this codec-operation measurement. Mutation fixtures are prepared before
  codec admission. A complete file owner must account for all the additional
  metadata, indexes, queues and batch storage already required by the pipeline.
- Requested allocation layouts are not allocator bin rounding, stack usage,
  OS caches or process RSS. Native C does not silently become bounded by a Rust
  trait; the actual allocator-aware adapters supply this evidence.
- This is the full-codec sequential prototype profile, not the sixteen Cargo
  feature combinations, qualified parallel contexts, complete target matrix,
  measured production MSRV or numerical performance calibration.
- Production errors must retain codec/resource/integrity causes and writer
  lifecycle semantics. The probe's static error messages and single-threaded
  Rc/Cell ledger do not establish that public error or concurrency implementation.
- No uncompressed/zlib writer profile is expanded by the native fixture producer;
  LZ4/Zstandard/XZ writing remains deferred. XXH3 vectors do not replace RNTuple
  checksum coverage, which keeps its independent previously agreed evidence.

The [release profile](initial-release-profile.md), [pipeline](ttree-pipeline.md),
[compatibility](milestone-one-compatibility.md) and [acceptance gates](acceptance-gates.md)
remain unchanged in their resource, fidelity and release requirements.
