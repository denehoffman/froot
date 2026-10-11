# Local I/O contracts

Decision ticket: [Design local I/O contracts that accommodate future remote range reads](https://github.com/denehoffman/froot/issues/6).

The user confirmed this contract and approved its documentation commit on
2026-10-11. The canonical decision is the [resolution comment](https://github.com/denehoffman/froot/issues/6#issuecomment-6115257114).
This document is its local design asset; storage backends are implemented later.

## Confirmed direction

- Read byte ranges at explicit absolute file offsets. Decoders do not rely on
  a shared mutable source cursor.
- Ship synchronous I/O first. Separate fetching bytes from interpreting
  buffers so a future async fetch pipeline can reuse interpretation logic.
  The async interface is a later decision; compatible operation semantics do
  not imply an async backend can simply be called through a blocking wrapper.
- Initially require a destination supporting sequential writes and patches at
  earlier positions, as needed for ROOT file/container publication.
- Expose a small public byte-source trait. Convenient file opening and supplied
  sources both cross this interface. Local-file and in-memory adapters give the
  seam two concrete implementations before remote backends are introduced.

## Confirmed source guarantees

- Discover the source length at opening/construction. Sizes and offsets use
  u64, with checked offset-plus-length arithmetic and bounded conversion of
  individual buffer lengths to usize. Unknown-length streams are deferred.
- The basic operation fills a caller-provided initialized byte buffer. Success
  means the entire range was filled; short reads are handled inside the adapter.
  Incomplete reads return an error. Buffer contents after an error are
  unspecified and must not be interpreted as a completed result.
- Contents must remain stable while a reader uses the source. The local adapter
  assumes no external modification, without mandatory full-file copying or
  hashing. Report detectable inconsistencies; this is not an enforced snapshot
  guarantee. Particular future backends may pin a revision.
- Supplied file and memory adapters support correct concurrent independent
  reads. Custom sources require Send + Sync when used by a parallel reader;
  the basic trait need not impose those bounds on local-only use.
- Concurrency guarantees correct ranges, not physical parallelism or unchanged
  cursor state for separately held OS handles. A backend may serialize reads.
- Validate each requested range against the known size. Empty ranges at valid
  positions, including exactly EOF, succeed without I/O; offsets beyond the
  declared length and arithmetic overflow are invalid requests.

Native positioned operations and a serialized cursor adapter can both satisfy
these semantics. A cursor adapter must guard the whole seek/exact-read operation;
every alias sharing that cursor must follow the same synchronization. File-handle
cloning alone does not provide an independent cursor.

## Source interface sketch

```rust
use std::io;

pub trait ByteSource {
    fn len(&self) -> u64;

    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()>;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
```

Two operations are required; is_empty is a derived convenience. Length is
captured at source opening/construction, so len is infallible and does not
perform a new metadata request. Source construction can fail with an I/O error.
The interface supports both generic use and dyn ByteSource. Parallel use adds
Send + Sync bounds; they are not imposed as trait supertraits.

Invalid ranges/overflow return an appropriate I/O error rather than a panic.
A valid declared range that cannot be completed, for example after truncation,
returns an EOF or other underlying I/O error. The source contract does not
guarantee cursor preservation for independently retained handles.

The basic safe operation takes initialized bytes. An implementation may inspect
the incoming slice; a caller cannot manufacture an uninitialized mutable byte
slice on the assumption that it will only be written.

Borrowed/shared range access is a possible separate optimization, requiring its
own lifetime and mutation guarantees. Multi-range fetching, coalescing, read-
ahead, and caching need not become mandatory trait operations. The fetch planner
can compose ranges over this interface; transport adapters may optimize internally.
Detailed budget, cache, and scheduling policies remain with the pipeline decision.

## Error and cancellation guarantees

Use standard io::Result for byte operations. The format/reader layer preserves
underlying causes while adding source, absolute offset, requested length, and
decoding context where available. Source I/O failures and malformed ROOT data
remain distinct concerns.

Adapters handle short reads and retry ordinary Interrupted failures. Other errors
propagate; the format parser does not impose a generic network retry policy.
Lock/poisoning failures become errors rather than panics in supplied adapters.
Specific future backends may offer explicit retry policies against a stable
source revision.

Cancellation is cooperative between synchronous operations. Stop issuing further
requests and do not publish batches whose completion follows cancellation.
An already-running operation may finish; immediate interruption is not promised.
Timeouts are backend-specific configuration. Cancellation is distinct from an
ordinary retryable operating-system interruption. A future async interface can
offer additional cancellation behavior with the same complete-success/error
range semantics.

## Destination contract

Use standard Write + Seek bounds for the initial writer. Froot's emission helpers
perform complete writes and positional patches; custom destinations can satisfy
the standard traits. A marker combining the bounds is only needed if a trait-
object destination is chosen later; no new mandatory sink interface is required.

The writer owns or exclusively borrows its destination. Independent cursor
aliases must not operate outside that exclusive access. Sequential emission
and patches are coordinated by the writer; parallel compression/encoding does
not imply concurrent writes through a shared destination cursor.

Failed writes may have persisted a prefix. The byte contract provides no rollback
or atomic record-write guarantee and does not blindly retry a failed append.
Writer failure state, ROOT finalization ordering, and publication semantics remain
with the separate writer-lifecycle decision.

Finalization must flush pending output. Flushing and requesting durable storage
are separate: an explicit durability request additionally calls a supported
backend synchronization operation, after flushing user-space buffers. Generic
Write::flush makes no durability promise. Unsupported durability must be explicit,
through a capability/bound or an error, rather than silently ignored. File/path
publication and directory-entry durability are writer-lifecycle policies.

## Adapter and failure scenarios

| Scenario | Required result |
| --- | --- |
| Two concurrent reads at different offsets | Both return their requested ranges; serialized execution is permitted |
| Non-Sync custom source | Usable locally; rejected by a parallel interface's bounds |
| Cursor-based compatibility adapter | One lock covers the whole seek/exact-read loop; every cursor alias shares that synchronization |
| Empty read exactly at EOF | Success without I/O |
| Out-of-bounds/overflowing range | Error, without indexing/offset panic |
| Incomplete exact read | Error; never parse partially filled output as a successful record |
| Same-size external modification | Outside the stable-input contract; no claim of universal detection or enforced snapshot |
| Partial destination write failure | Propagate error; no rollback or whole-append retry promise |
| Cancellation during a blocking operation | Operation may finish; do not publish its batch after cancellation |

## Completion and follow-on decisions

The concrete sketch and its guarantees are confirmed.
Remote protocols/authentication, async integration, optional borrowed ranges,
memory-budget enforcement, cache/prefetch policy, and writer lifecycle mechanics
remain with the map's existing follow-on questions. This interface keeps byte
fetching separate from ROOT schemas, decompression, and class streamers.

## Related decisions

- [Local positioned-I/O facts](../research/local-io-contract-facts.md).
- [Shared type model](type-model.md).
- [Milestone-one compatibility](milestone-one-compatibility.md).
- Writer lifecycle and finalization details belong to [Define incremental new-file writing and finalization semantics](https://github.com/denehoffman/froot/issues/9).
- Batch ownership and projected-access interfaces belong to [Design typed and dynamic projected event-batch access](https://github.com/denehoffman/froot/issues/7).
- Total memory budgets, cache policy, and pipeline scheduling belong to [Choose the bounded-memory TTree reading and writing pipeline](https://github.com/denehoffman/froot/issues/12).
