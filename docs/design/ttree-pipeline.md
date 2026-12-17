# Bounded-memory TTree reading and writing pipeline

Decision ticket: [Choose the bounded-memory TTree reading and writing pipeline](https://github.com/denehoffman/froot/issues/12).

The user confirmed the shared understanding and approved updating, committing,
and pushing these documents on 2026-10-12. The canonical decision is the
[resolution comment](https://github.com/denehoffman/froot/issues/12#issuecomment-6127002678).
This is a local design asset. No production pipeline, fixture, benchmark, or
prototype is implemented here. Exact Rust names are illustrative and will be
checked by the prototypes.

## Confirmed direction

- Use a shared hard memory budget per reader or writer for its metadata,
  working buffers, caches, queued work, and reader-produced batches retained by
  callers. Charge shared allocations once using allocated capacity. Caller-owned
  writer input and destination storage remain outside the budget. Process RSS is
  a separate measurement. Retained batches reduce the capacity for further work.
- Start with synchronous ordered execution and one worker. Keep fetching,
  decompression, interpretation, and output emission as distinct internal stages
  so bounded parallel execution can be enabled explicitly. Worker counts and
  queued work fit the same budget. Sequential custom sources/codecs need not
  satisfy thread-sharing requirements.
- Separate an event-count cap and desired decoded-byte target from the hard
  budget. Targets guide batch sizing; the budget controls admission. Variable
  event sizes and physical basket requirements prevent exact byte-target promises.
- Caller-retained batches can cause recoverable memory pressure. Do not block
  waiting for their release or advance past unpublished events. Provide an
  explicit retryable read operation; the ordinary iterator may report pressure
  and stop. Dropping retained batches permits a retry through the explicit path.
- Evict optional caches and reduce the batch before rejecting necessary work.
  If one event plus required decoding workspace cannot fit, return a contextual
  resource-limit error rather than silently increasing the budget or splitting
  one event into multiple public batches. A caller can explicitly raise the
  budget and retry.
- Framework allocation/reservation helpers account for storage. Cooperating
  custom codecs account for scratch and retained plan storage, including their
  own allocations. Rust cannot enforce this against arbitrary custom code; a
  codec unable to meet the contract cannot claim bounded-memory execution.
- Caches/read-ahead are optional byte-bounded uses of the shared budget. Evict
  unused cached data and cancel speculative work before rejecting necessary work.
  Published retained batches remain valid and cannot have their storage reclaimed.
  Default synchronous execution needs no speculative read-ahead.
- Initially decode complete admitted baskets and map each branch's entry ranges
  into contiguous logical event batches. Batches need not align with baskets or
  clusters; every selected branch's baskets need not be simultaneously resident.
  Account compressed input, decompressed storage, and decoded output together.
  Selected-block decoding requires separate addressing/context/integrity evidence
  and is deferred rather than assumed as the initial route.
- No disk spilling is included in this milestone. Accumulating indexes and
  metadata remain in the memory budget and encounter explicit resource limits.
  There is no spool optimization or spool prototype to implement now.
- Writer basket sizes are targets distinct from hard limits. Reuse buffers and
  flush branches independently while preserving event order and dependencies.
  An event exceeding the target can use a larger basket only if hard memory and
  format limits permit it. Do not require a full target-sized payload allocation
  for every branch simultaneously.
- Admit writer metadata growth together with required finish workspace. Reject
  known requirements before mutation when they cannot fit; unexpected later
  failures follow the agreed Failed lifecycle.
- Prefer compact decoded columns over pinning a whole basket for a small view.
  Share storage when representation, alignment, lifetime, and retained capacity
  make it useful. Reuse buffers only after exclusive ownership returns. Charge
  temporary allocations during growth and conversion.
- Bound optional parallelism by workers, in-flight work, and memory reservations
  before launch. Publish in entry order and coordinate destination writes through
  one owner. Prioritize the earliest unfinished work; later results cannot consume
  all space needed to complete it. Cancellation stops new work and later batch
  publication.
- Add a separate throwaway pipeline feasibility probe for unequal branch
  boundaries, retained-batch pressure/retry, oversized units, and writer index
  growth/finalization. It tests accounting and scheduling rather than replacing
  the acceptance plan's performance calibration.

## Accounting and admission

Each reader/writer has a budget controller retained by the allocations it owns
or shares. Reader-produced immutable batches keep their accounting alive even
after the reader is dropped. Cloning a shared buffer does not double-charge its
payload; the allocation is released from accounting only when its last owner
releases it. Descriptor, queue, map, and scratch capacities are also charged.

The [module/interface architecture](module-interfaces.md) makes that owner scope
explicit: one opened file reader shares its controller across its metadata,
dataset plans/readers, caches, loaded objects, and retained batches. Dataset
handles do not implicitly create additional budgets. Independently opened file
readers have separate explicit budgets. One file writer similarly shares its
controller across all datasets, named objects, and finalization work.

Reserve before allocation, capacity growth, decompression, or launching work.
Reservations and live allocations together must fit the limit, without counting
the same bytes twice when a reservation becomes an allocation. Growth can need
old and new allocations simultaneously, so charging only the final length is
insufficient. Moving storage from work buffers into a batch transfers ownership
without making its charge disappear. Allocator bookkeeping/rounding, stacks,
code, OS caches, and external allocations are not a process-RSS guarantee;
report the accounted-capacity definition and its exclusions.

Account persistent schema/binding metadata, basket/offset indexes, input buffers,
decompressed buffers, decoded columns, reference maps, codec/compression workspace,
reusable pools/caches, queued results, and finalization work. Preparation/opening
can fail if required metadata or plan storage cannot fit. A large input batch
does not justify allocating its complete decoded/encoded counterpart at once.

Framework helpers allocate/reserve through this controller. Cooperating codecs
use those helpers or reserve their own retained/transient capacity, with release
tied to actual ownership. Codec-library state is part of workspace, not free
because a third-party implementation allocates it. An implementation without a
usable workspace bound cannot promise execution under the declared hard budget.
This is an extension contract, not enforcement against arbitrary hidden custom
allocations. Separate accounted storage from RSS in diagnostics and measurements.

Controls include a finite memory limit, event-count cap, desired decoded-byte
target, writer basket targets, and explicit optional concurrency/cache limits.
Validate configuration and report unusable combinations rather than silently
raising limits. Exact defaults and tuning values need prototype/calibration
evidence; the numbers in other examples are not universal defaults or guarantees.

## Reader stages and event ranges

Preparation resolves selected logical fields and required physical dependencies
using actual schemas and admitted codecs. Each branch has its own basket entry
ranges and addressing mode. Select a contiguous logical interval constrained by
row cap, byte target, and currently available storage. A cluster can guide
locality but is not the public batch unit.

For required branches/dependencies, fetch checked ranges and decompress complete
admitted baskets with their actual framing and integrity checks. Produce compact
selected columns for the requested interval; process baskets/branches in a
dependency-valid order and release unnecessary intermediates rather than holding
every selected basket simultaneously. A counter branch, offset generation, or
memberwise transport can require additional entries or coordinated work. An
unsplit projection can require parsing discarded members. Explain these costs
without exposing hidden dependencies as extra requested fields.

Compression blocks are byte units and may cut through events, values, or offset
tables. Whole-basket decoding is the initial strategy, not a claim of per-event
decompression. Huge baskets can therefore exceed the configured budget even
when the selected logical output is small. Selected-block or streaming decoding
is deferred until addressing, integrity, codec workspace, and parser/reference
state across buffers are independently demonstrated.

Preserve context for the actual admitted serialization scope. Ordinary branch
entries reset their object maps, but nested parsing within that entry must retain
its context; custom transport can declare a different supported scope. Do not
reset references merely because a compression block or public batch changes.
Retained selected reference targets/context belong to immutable batch storage.
Persistent TRef resolution and cyclic graphs remain outside milestone one.

Before publishing, verify entry range, projected shape, offsets/counts, validity,
reference context, and required framing. Every selected value is ready; views
perform no hidden file I/O. Publish in order only after validation. Partial
working output is discarded/reset on failure, leaving earlier batches valid.

## Pressure, retry, and progress

If the next interval cannot fit, first release optional unused cache/pool storage,
cancel speculative work, and reduce the interval. Return a batch containing
complete events when such an interval fits; targets may produce shorter batches.
Never split one event across public batches to hide an admission failure.

If retained output pins required capacity, return recoverable pressure promptly.
Do not block waiting for the caller, whose next action may be dropping a batch
on the same thread. Preserve the next unpublished entry position. Internal reads
or decoding may have occurred; retry can reconstruct discarded work against the
stable source without skipping or duplicating published events.

An explicit operation has the illustrative shape
`try_next_batch(&mut self) -> Result<Option<EventBatch>>`. After releasing retained
batches, the caller can invoke it again. If a necessary event/physical unit plus
workspace cannot fit even without optional retention, report a resource-limit
error. The caller can explicitly raise the budget and retry when supported;
configuration never silently expands. A lower limit cannot revoke live buffers.

The ordinary fallible iterator adapter reports an error and stops. Dropping that
adapter allows explicit retry on the underlying reader for recoverable resource
pressure. I/O/corruption/codec errors retain the agreed terminal default behavior;
they do not become retryable merely because memory-pressure recovery exists.
Cancellation follows cooperative I/O rules and does not publish subsequent work.

Diagnostics distinguish retained-output pressure, a necessary unit that cannot
fit, format limits, and malformed data. Report configured limit, accounted live/
reserved capacity, pinned versus evictable storage, stage, affected field/branch,
entry interval, and known physical/decoded requirements. Unknown requirements
are labeled unknown rather than an invented exact minimum.

## Copying, reuse, and caching

Decode byte order and representation into native primitive/shared-shape columns
without constructing an owned Rust object per event. Prefer compact output for
small projections. Byte strings or other suitable regions may share storage if
validated representation/lifetime and charged retained capacity justify it.
Unaligned/network-order file bytes are not automatically native typed slices.

Transient decompression, conversion, offsets, and codec state may require copies.
The design promises neither universal zero copy nor a fixed copy count. Benchmark
compact output against justified sharing for retained small views; charging the
whole pinned allocation makes its trade-off visible.

Recycle a buffer only after all immutable owners release it. Reusable spare
capacity remains charged while pooled; release it under pressure. Cache reusable
physical/decoded work only with byte accounting and identity that includes source,
schema, representation, registry/policy, and projection as applicable. Eviction
affects optional unused cache ownership, not the validity of published batches.
Default operation has no speculative read-ahead. Optional caching/prefetch cannot
take the reservation required by current necessary work.

## Writer stages without disk spilling

Fixed target schemas and prepared encoders remain the writer contract. Bind input,
perform available preflight checks, and consume ordered events in internal pieces.
Use demand-driven per-branch payload/offset storage; do not eagerly allocate a
full basket target for every branch. Flush individual branches to make space
where format/dependency rules permit different basket boundaries.

An entry can exceed a basket target if it fits the hard budget and applicable
format lengths/counts. Reserve payload growth, compression workspace/output,
offsets/maps, and resulting index growth. Where sizes are only discovered during
encoding, checked growth can still fail after mutation, making the writer Failed.
Partial input acceptance/output never permits blind whole-append retry.

Compress admitted baskets through the selected verified codec route and emit
through the exclusive destination coordinator. Account input, compression state,
compressed result, and any completed queued work together. Synchronous append
does not return while retaining unaccounted caller input; retained copies are
writer-owned and charged.

Keep branch basket indexes, cluster metadata, directory keys, schema declarations,
and owner metadata in memory. No metadata/payload spill files, implicit spool
paths, or disk quotas are introduced. Path writer staging already required for
publication remains unchanged; it is not a memory-spilling optimization.

Track final metadata serialization requirements as indexes/objects grow. Reserve
enough capacity for the selected finish route, including simultaneous live
indexes, serialization buffers, compression workspace, and bookkeeping. Admit
growth only when that known finish requirement still fits. Reuse/release payload
buffers where possible rather than unnecessarily adding their peak to finish.
The prototype must validate this accounting against actual representative output.

Format lengths, byte counts, reference-map offsets, and array counts impose limits
separate from RAM. Wide file seeks do not widen every serialized object length.
Reject known impossible additions before mutation; unexpected later failures
remain explicit Failed outcomes. A successful append is not a universal promise
that finish cannot fail from I/O, codec, or otherwise unknown requirements.

Finite budgets therefore limit indexes/object inventories even if all event
payloads have been flushed. The writer does not promise arbitrarily long files
under constant RAM. Finish emits the required tree/container metadata, patches
headers, flushes/syncs as requested, and publishes under the existing lifecycle.

## Optional parallel execution and backpressure

Synchronous single-worker ordered execution is the default. An explicit parallel
configuration adds suitable Send/Sync bounds to sources/plans/contexts and limits
workers and in-flight units. Sequential adapters/codecs retain their eligibility.
Immutable prepared plans and independent mutable execution contexts prevent
accidental cross-job state; actual sharing follows declared Rust bounds.

Reserve known workspace/output requirements before launch. A job with uncertain
growth obtains additional reservation or fails under the same budget; it cannot
allocate speculative work without accounting. Queues are bounded in bytes as
well as work count. Out-of-order completed results remain charged while waiting
for ordered publication.

Give the earliest unfinished interval the space and scheduling priority needed
to make progress. Do not launch later jobs that could exhaust that reservation;
cancel/release speculative work when necessary. Backpressure stops producing new
work rather than waiting indefinitely for caller-pinned output. Reduce optional
parallelism or return resource pressure if minimum required work cannot fit.

Worker compression/interpretation does not grant concurrent cursor writes.
One coordinator emits baskets and updates writer indexes. Append preserves its
synchronous ownership/acceptance contract. On cancellation or failure, stop new
jobs and publication, allow running synchronous operations to finish, and clean
up unpublished work without touching earlier batches or published paths.

## Evidence and follow-on probe

The primary-source [pipeline prerequisites](../research/ttree-pipeline-facts.md)
establish basket/block/entry distinctions, growing indexes, codec workspace and
integrity constraints, and format lengths. They do not prove this scheduler,
accounting implementation, or a throughput claim.

The separate [Validate bounded-memory TTree pipeline feasibility with a throwaway prototype](https://github.com/denehoffman/froot/issues/16)
ticket depends on this decision. It should provide
evidence before the module-boundary decision, while the existing ergonomic
prototype can proceed independently. Probe unequal branch boundaries and
dependency ordering, retained-output accounting/retry, oversized units, bounded
out-of-order scheduling, and no-spill metadata growth/finish reservations.

Use instrumented allocations/reservations and a narrowly representative finalized
TTree checked by ROOT to distinguish a modeled scheduler from actual serialization
evidence. Explicitly identify stubs and unproven generalizations. Failure to stay
within the budget, progress without deadlock, or finalize admitted representative
output should revise this design rather than be hidden by relaxed limits.

The [pipeline feasibility review](ttree-pipeline-feasibility.md) records the
current probe and its human-review status. Its reader transport and scheduling
are modeled; the fixed-schema Rust basket/index output and accepted-prefix
finalization are independently checked by ROOT. General metadata serialization
and actual codec workspace bounds remain outside that proof.

Performance hypotheses are that branch/basket reuse avoids repeated necessary
decoding, compact projections avoid excessive retained storage, and optional
parallelism helps only when its added workspace and ordering queues fit. Measure
those costs under the [acceptance plan](acceptance-gates.md); fixed reference and
release calibration remain separate from this feasibility probe.

RNTuple keeps its own page/cluster engine under the later format decision. Budget
ownership/reservations, immutable batches, ordering, and explicit limits can be
shared concepts without interpreting RNTuple storage as TTree baskets. Selected-
block decoding and spilling remain future optimizations, not first-milestone work.

## Related decisions

- [Shared type model](type-model.md).
- [Local I/O contracts](local-io-contracts.md).
- [Projected event-batch access](projected-batch-access.md).
- [Streamer contracts](streamer-codecs.md).
- [New-file writer lifecycle](new-file-writing.md).
- [Acceptance gates](acceptance-gates.md).
- [Validate batch and streamer ergonomics with a throwaway prototype](https://github.com/denehoffman/froot/issues/13).
- [Define the RNTuple milestone and format-specific design boundaries](https://github.com/denehoffman/froot/issues/14).
