# Sources, memory, and I/O guarantees

## Byte sources

For a local file, use `RootFile::open(path, options)`. External implementations
use the public `ByteSource` trait without mandatory `Send`/`Sync` bounds;
`FileSource`, `MemorySource`, and `CursorSource` supply standard adapters.
Use `CursorSource::new(reader)` for a `Read + Seek` cursor. The adapter reads
from the supplied stream directly and captures its length by seeking to EOF.
Cloned adapters share one cursor and serialize each full seek-and-read operation.
Route concurrent access to that cursor through the adapter's clones.
Sequential readers also accept cursor types and custom sources that live on a
single thread.

The source must keep its bytes stable while the reader uses it. Empty ranges
through the captured EOF succeed without I/O. Detectable truncation produces
`UnexpectedEof` when a requested range becomes incomplete. `RootFile` adds the
absolute offset and requested length to the original I/O error. Failed reads
have unspecified buffer contents, and only complete buffers reach the parser.

## Owner budgets and retry

The event cap and decoded-byte target guide sizing. Hard budget pressure reduces
the candidate batch down to one complete event before returning `ResourceLimit`.
The whole required basket must still fit alongside retained/output storage.
`try_next_batch()` preserves the next unpublished entry on resource refusal:
release retained batches or explicitly raise the file budget, then retry. The
`batches()` adapter reports one error and stops; dropping it permits explicit
resource retry. I/O/corruption/allocation errors terminate that reader. No failed
batch is published. Read errors preserve source causes/ranges and include a
`read_context` with dataset key, field index, attempted entries and accounting.

`ReadOptions::default()` chooses a finite budget when the file opens.
The limit is `min(8_000_000_000, floor(4 * capacity / 5))`. macOS and
Windows query physical RAM. Linux caps physical RAM by detectable
applicable cgroup ceilings and ancestors.
It uses total capacity, rather than current available/free memory, and records
the sampled numbers/controller kind in `budget_basis()`. Missing or unreliable
capacity information produces `Configuration` with an explicit-limit remedy.
`ReadOptions::with_budget(bytes)` bypasses detection and may exceed the automatic
cap. `budget_bytes()` on options now returns `Some(bytes)` for an explicit choice
or `None` for automatic selection; the resolved limit is in `accounting()`.

Detection maps process membership to cgroup v1/v2 mounts, follows visible
ancestors, decodes mount escapes, recognizes unlimited controls and distinguishes
expected root/inactive interfaces from unexpectedly missing controls. Kernel
interfaces follow the [cgroup v2 documentation](https://www.kernel.org/doc/html/latest/admin-guide/cgroup-v2.html),
[v1 memory documentation](https://www.kernel.org/doc/html/latest/admin-guide/cgroup-v1/memory.html)
and [MemTotal definition](https://www.kernel.org/doc/html/latest/filesystems/proc.html).
Namespaces can hide constraints and administrators can change limits after
sampling; the recorded basis is an opening-time observation.

Automatic detection uses the same owner controller under the policy's 8 GB
ceiling while sampling, with its input, path and fixed byte workspace charged.
It refuses opening if the resolved limit cannot cover the observed probe peak;
it never raises that limit to make a probe pass. Explicit opens skip this work.

`memory_budget()` returns the shared controller; `accounting()` reports live
allocations and active reservations, including controller/catalog metadata,
buffers and fixed byte workspace. Caller source storage, allocator overhead and
rounding, bounded diagnostics, ordinary runtime stacks and OS caches are excluded;
this is not an RSS limit. Independently opened files retain independent scopes.
`MemoryBudget::allocate_buffer` and `reserve` let cooperating code admit storage
and workspace. Buffer replacement admits old and new storage together; refusal
preserves the old data. Dropping storage/reservations releases their charges.

`set_limit` changes the owner's limit explicitly. Reducing it below live usage
preserves immutable data and blocks further admission until enough storage is
released or the caller raises the limit. Historical peaks and the opening-time
basis remain available. The coordinating thread owns budgets, buffer
reservations, catalogs, and file owners during parallel work.

## Key catalogs and retained metadata

Directory views borrow the file. `key_catalog()` returns owned immutable
metadata: cloning a catalog shares one charged allocation, and its descriptors
remain inspectable after directory views and the file reader are dropped. The
last catalog owner releases that storage. Tree metadata, schemas, prepared
plans, readers, basket input and retained batch output use this same controller. Lookup/raw
getters perform no hidden source I/O; foreign-file/wrong-directory descriptors
are rejected before navigation I/O.

## Compression

The default `zlib`, `lz4`, `zstd`, and `lzma` features read compressed key
payloads, `StreamerInfo`, TTree baskets, and RNTuple pages and envelopes.
RNTuple metadata associations and present page checksums are verified before
publishing selected values. See the [RNTuple codec corpus](../../../tests/fixtures/rntuple_codecs/README.md).
ROOT `ZL` blocks finish a zlib stream with
Adler-32 integrity. ROOT `L4` blocks verify the stored big-endian XXH64 over the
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

Preflight checks admit pending payload, replacement indexes with old/new storage
coexisting, and known final output extents before changing append/output state.
Resource rejection here preserves `Open`. Once encoding or output mutation has
begun, I/O failure makes the writer terminal `Failed`; further append/flush/finish
cannot repair it or emit more format bytes. Errors retain the original cause,
known entry progress and the charged target schema. Do not retry a failed append.

Finish streams tree/branch/leaf metadata, built-in StreamerInfo declarations,
directory keys and free-tail bookkeeping, patches the header, then flushes. The
writer reserves bounded finish framing workspace and conservatively accounts
the shared immutable built-in declarations per owner. Growing indexes remain
charged; this makes no constant-memory claim for unlimited basket counts.
Raw metadata streams through seek patches in the destination. The compressed writer
stages one metadata key at a time in charged memory. The declaration table
contains class names, versions, members and checksums. Rust encodes all strings,
object framing, references, indexes and file bookkeeping.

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
timestamp, and a nil file UUID. See the [writing guide](../guide/writing.md#set-publication-and-durability-policies)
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
