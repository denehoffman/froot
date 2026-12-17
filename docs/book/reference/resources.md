# Sources, memory, and I/O guarantees

## Byte sources

For a local file, use `froot::open(path)` or `RootFile::open(path, options)`.
Use `RootFile::from_source` for other inputs. froot provides `FileSource`,
`MemorySource` and `CursorSource`. You can implement `ByteSource` without
`Send` or `Sync` for a sequential reader.

`CursorSource::new(reader)` accepts a `Read + Seek` cursor and measures its
length by seeking to the end. Clones share the cursor and serialize each
seek and read as one operation. Route all concurrent access through those
clones to keep the cursor position consistent.

The source must keep its bytes stable while the reader uses it. Empty ranges
through the captured EOF succeed without I/O. Detectable truncation produces
`UnexpectedEof` when a requested range becomes incomplete. `RootFile` adds the
absolute offset and requested length to the original I/O error. Failed reads
have unspecified buffer contents, and only complete buffers reach the parser.

## Owner budgets and retry

When a batch would exceed the memory budget, the reader tries fewer entries,
down to one complete event. The required basket and the decoded output still
have to fit alongside any batches you hold.

If `try_next_batch()` returns `ResourceLimit`, release earlier batches or
raise the limit, then retry. The reader resumes at the same entry. If you
use `batches()`, drop the stopped iterator before retrying on the reader.
I/O errors, corrupt data and allocation failures stop the reader. You
never receive a partial batch. The error retains its cause and source range.
`read_context` adds the key, field index, attempted entries and memory usage.

### Automatic and explicit limits

The default limit is `min(8_000_000_000, floor(4 * capacity / 5))` bytes.
Capacity means physical RAM on macOS and Windows. Linux also considers
visible cgroup limits. The calculation uses total capacity at open time.
`budget_basis()` reports the measurements and controller used.

If detection fails with `Configuration`, set `ReadOptions::with_budget(bytes)`.
This skips detection and allows a limit above the automatic cap.
`budget_bytes()` returns `Some(bytes)` for an explicit limit or `None` for
automatic selection. After opening the file, use `accounting()` to see
the actual limit.

Detection maps process membership to cgroup v1/v2 mounts, follows visible
ancestors, decodes mount escapes, recognizes unlimited controls and distinguishes
expected root/inactive interfaces from unexpectedly missing controls. Kernel
interfaces follow the [cgroup v2 documentation](https://www.kernel.org/doc/html/latest/admin-guide/cgroup-v2.html),
[v1 memory documentation](https://www.kernel.org/doc/html/latest/admin-guide/cgroup-v1/memory.html)
and [MemTotal definition](https://www.kernel.org/doc/html/latest/filesystems/proc.html).
Namespaces can hide constraints, and administrators can change limits
after the file opens. The probe itself counts toward the 8 GB ceiling.
Opening fails if the final limit is below the probe's peak.

### What counts toward the limit

`memory_budget()` gives you the shared budget for one open file.
`accounting()` includes metadata, buffers, workspace and reservations.
Process memory can be higher. The budget excludes the caller's source
storage, allocator overhead and rounding, bounded diagnostics, thread
stacks and operating system caches. Each open file has its own budget.

Use `MemoryBudget::allocate_buffer` and `reserve` to include your own
storage and workspace. Replacing a buffer temporarily counts both buffers.
If the replacement would exceed the limit, the old data stays intact.
Dropping a buffer or reservation frees its charge.

`set_limit` preserves existing values. If you lower the limit below current
usage, further reservations fail until usage drops or you raise the limit.
The original budget basis and historical peaks remain available. During
parallel work the coordinating thread owns the file, budget, reservations
and catalogs.

## Key catalogs and retained metadata

A directory borrows the file. A `key_catalog()` owns its metadata. Clones
share one allocation until the last copy drops. You can still inspect keys
after the file closes. Lookups read no additional bytes. Navigation rejects
keys from another file or directory before doing I/O.

## Compression

The default `zlib`, `lz4`, `zstd`, and `lzma` features read compressed key
payloads, `StreamerInfo`, TTree baskets, and RNTuple pages and envelopes.
RNTuple metadata associations and present page checksums are verified before
publishing selected values. See the [RNTuple codec corpus](../../../tests/fixtures/rntuple_codecs/README.md).
The `zlib` feature reads both legacy `CS` blocks (raw DEFLATE) and `ZL`
blocks (zlib with an Adler-32 checksum). The zlib writer emits `ZL`.
ROOT `L4` blocks verify the stored big-endian XXH64 over the
compressed bytes before raw-block decoding. ROOT `ZS` blocks verify a Zstandard
frame and its checksum when present. ROOT `XZ` blocks validate an XZ stream
through its data checks, index, and footer. Each block consumes its full input
and produces the declared length. Basket entries and offset tables are
interpreted after the entire unit is validated. Structure errors in decoded
data identify the stored key or basket. Each reader codec can be enabled on its
own. With `--no-default-features`, raw records work and required compressed
units report `Unsupported`. The zlib workspace checks cover little-endian
64-bit x86 and Arm. Zstandard and XZ use statically linked Zstandard 1.5.7
and liblzma from XZ Utils 5.8.4 on those architectures under Linux, macOS,
and Windows. Building either native codec requires a C compiler. Their
decoder allocation callbacks charge workspace to the same file owner as
the stored and decoded buffers.

A zlib decoder reserves 256 KiB before decoding its first block and reuses
that workspace across blocks in the same unit. On the same native platforms,
the default `libdeflate` feature accelerates zlib reads, including streams
written at level 1. Other zlib builds use miniz. Both paths validate the
Adler-32 checksum, exact output size and consumption of the whole stream.

[Writer compression](../guide/writing.md#select-output-compression) uses the
same feature switches. Each encoder owns its workspace before the first
write. A zlib encoder reserves 1 MiB per instance. On the same native
platforms, the default `libdeflate` feature uses statically linked
libdeflate 1.27 at levels 2 through 9. The per-instance allocator limits
its single workspace allocation to that reservation. Level 1 writes and
other zlib builds use miniz.

Blocks hold up to 65,535 decoded bytes for classic ROOT keys and
baskets, or 65,536 bytes for RNTuple pages. Fast LZ4 uses a raw block and
a big-endian XXH64 checksum. Zstandard uses a fixed
context sized for these blocks and twice the ROOT level as its native
level. XZ uses a single LZMA2 stream per block with CRC32 and a dictionary
of at most 64 KiB. Each worker has its own workspace. The writer falls
back to sequential compression when the byte limit cannot admit two
workers.

## Writer failure and finalization

Before accepting an append, the writer checks that it can hold the
pending data and indexes and represent the resulting file size. If this
check exceeds the budget, the writer stays `Open`. An I/O failure during
encoding or output puts the writer in `Failed`. Stop appending. The error
retains its original cause, entry progress and target schema.

`finish` writes the tree metadata, StreamerInfo, directory keys and free
space records, patches the header and flushes the destination. The budget
covers temporary buffers, built-in declarations and indexes. Index memory
grows with the basket count. Raw metadata uses seeks to patch the output.
With compression, the writer buffers one metadata key at a time.

Finish and abort consume the writer and return the supplied destination on both
success and failure. `WriteFailure` exposes `destination`, `error` and `progress`.
Successful `Finished` also includes the target schema, file version, entries and
extent. `Incomplete`, `Finalized` and `Flushed` progress distinguish incomplete
direct output from fully emitted metadata whose final flush failed. No supplied
bytes are deleted/truncated by abort. Drop performs no I/O or finalization.
Caller input, destination storage, allocator overhead and bounded diagnostics
are excluded from the working-memory limit. Retained schemas keep their charges.

The standalone scalar TTree writer chooses narrow or wide ROOT positions as
the file grows. It emits cycle 1, ordinary scalar baskets, a deterministic
timestamp, and a nil file UUID. See the [writer reference](writer-options.md#set-publication-and-durability-policies)
for file sync and publication, and the [compatibility scope](README.md#compatibility-and-evidence)
for tested container and class layouts.

## Cooperative cancellation

Pass a shared `CancellationToken` through `ReadOptions::with_cancellation` or
`WriteOptions::with_cancellation`. Calling `cancel` on any clone requests
cancellation. An in-flight synchronous source, codec, or destination call can
finish. froot checks the token before starting further work and before handing
back a completed batch or publishing a path.

A cancelled reader releases its pending batch and optional cache. Batches
already returned remain usable. `next_entry()` identifies where to start a
new read with a fresh token.

After cancellation is observed on an open writer, it enters `Failed` and
releases pending output storage. Terminal abort or finish reports
`ErrorKind::Cancelled` with entry progress. A supplied destination comes back
with the bytes it received. If cancellation arrives during a successful path
publication, the error reports the published file and preserves it.

## Bounded parallel reads and compression

Reads and writes use a single worker by default. For an ordinary primitive
branch, use `PreparedRead::parallel_reader` with `ParallelOptions`. The
source must implement `Send + Sync`. Workers fetch complete baskets into
independent buffers, and the caller thread validates, decodes, and publishes
batches in entry order. Use `reader` for projections and custom decoder plans.

For native scalar, fixed-array, byte string, and ROOT-streamed RNTuple fields,
use `RNTuplePreparedRead::parallel_reader`. A `Send + Sync` source supplies
page bytes to bounded workers, which verify the stored checksums. Page
decompression, custom class decoding, and ordered batch publication stay on
the caller thread. Composite projections and linked attributes use `reader`.

For any compressed output, set `WriteOptions::with_parallel_compression` for TTree and
coordinated files, or `RNTupleWriteOptions::with_parallel_compression` for a
standalone RNTuple. Workers compress independently framed blocks. Record
encoding, cursor writes, and file finalization stay on the caller thread, so
sequential encoders and destinations remain usable.

Both routes admit worker storage through the file's memory budget before
launch. The worker count caps each group of in-flight blocks, baskets, or pages. The
byte limit also covers completed results waiting to be consumed. Optional
parallel work gives way to sequential execution under memory pressure. A
cancelled or failed group releases unpublished work after its running calls
return.
