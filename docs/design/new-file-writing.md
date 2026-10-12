# Incremental new-file writing

Decision ticket: [Define incremental new-file writing and finalization semantics](https://github.com/denehoffman/froot/issues/9).

The user confirmed the shared understanding and approved updating, committing,
and pushing these documents on 2026-10-11. The canonical decision is the
[resolution comment](https://github.com/denehoffman/froot/issues/9#issuecomment-6117710865).
This document is its local design asset. Names and helper signatures are
illustrative; the ergonomic prototype will test their exact form. No production
implementation is included.

## Confirmed direction

- Establish each dataset's output schema explicitly before its first append.
  Include required fields, class versions, and encoding targets; permit empty
  datasets. Collection lengths vary by event, but changing fields/types requires
  a new dataset. Schema-inference helpers are explicit conveniences.
- A successful synchronous append consumes the input into emitted bytes or
  writer-owned buffers. Callers can release/reuse their input batch on return.
  Acceptance does not imply flush, file finalization, or durable storage.
- Require explicit fallible finish. Emit remaining data and required metadata,
  patch applicable headers, and flush output. Dropping an unfinished writer
  releases resources without silently claiming successful finalization.
- Once encoding/I/O work may have changed output or append state, a failure
  makes the writer unusable for further appends or successful finalization.
  Preserve diagnostics and allow cleanup; do not blindly retry. Input validation
  failures before acceptance/output changes leave the writer usable.
- Path-based creation writes a sibling temporary file and publishes the requested
  path only after successful finalization. Refuse to replace an existing target
  unless explicitly requested. Publication must be race-safe; unsupported
  guarantees produce an explicit error. Supplied destinations receive writes
  directly instead of inheriting path-publication guarantees.
- Flush closes pending data baskets and flushes destination buffering, keeping
  the writer open. It does not finalize the file, publish its final path, promise
  durability, or provide a supported readback checkpoint.
- Expose a configurable writer-controlled memory limit covering payload buffers,
  codec/compression working storage, and growing metadata indexes. Chunk large
  batches when possible; fail explicitly if required work cannot fit. Document
  exclusions including caller-owned input and destination storage. Detailed
  accounting/spilling strategies remain the pipeline decision.
- Permit adding datasets, directories, and named objects while the file is open.
  Dataset schemas remain fixed; the file writer coordinates metadata and directory
  entries. Reject accidental duplicate names within a directory. Intentional
  key-cycle behavior must be explicit rather than inferred from duplicate names.
- Ordinary finish flushes output. Stronger explicit options request file
  synchronization and, for durable path publication, containing-directory
  synchronization. Reject unsupported requests before writing. File-content
  durability and pathname durability remain distinct.
- Finish consumes the writer and returns a completion receipt or an error with
  the last completed stage. Errors after publication identify that the finalized
  file is already visible even if later synchronization failed. Supplied
  destination ownership is returned on success and failure.
- Provide explicit fallible abort and best-effort Drop cleanup of private path
  staging files, with optional retention for diagnostics. Never remove a
  published target because a later durability step failed. Supplied destinations
  retain partial bytes rather than being truncated or deleted during cleanup.
- Require initially empty supplied destinations, checked before emitting data,
  and begin at offset zero. Reject nonempty destinations instead of silently
  truncating or modifying them.

## Writer lifecycle and acceptance

The file writer owns or exclusively borrows its destination and coordinates all
datasets and named objects. Its lifecycle is Open, Failed, then terminal finish
or abort. A successful finish returns a completion receipt, not another open
writer. A failed terminal finish returns progress/diagnostics and any supplied
destination, not a writer available for further append. Exact Rust state types
are prototype work; runtime checks must uphold the same lifecycle if enums are
used instead of typestate.

While Open, callers can establish datasets/directories, append data, write
supported named objects, and flush. Every dataset has an explicit fixed output
schema and prepared encoding target. Schema inference is opt-in and freezes the
resulting schema; it cannot infer an empty tree or silently evolve later fields.
Event and collection lengths can vary within the declared shapes. A zero-row
append adds no entries. An empty declared dataset remains a valid file object.

Append accepts compatible columns or explicitly constructed row inputs through
the agreed output mappings. A batch may be consumed in smaller internal pieces;
its successful return means all its requested events were accepted in order,
with no borrowing of caller input beyond the call. Any retained or copied data
belongs to accounted writer storage. Success does not mean every accepted byte
has reached the destination, nor that the file is finalized or durable.

Preflight schema/shape/capability validation that changes no append/output state
is a recoverable error. Encoding, I/O, or resource failure after work may have
changed state makes the writer Failed. A failed call can have emitted or accepted
a prefix internally; it does not grant permission to retry the whole input.
Only successfully finalized output promises all successful appends together.
Errors identify the affected dataset and available append/entry/encoding/I/O
context. No rollback or per-append transaction is promised.

After Failed, further append/flush/add-object attempts fail without additional
format emission. Explicit abort can release resources; a finish attempt reports
the original failed state rather than repairing the file. Cancellation after
work begins follows the same incomplete-output lifecycle; synchronous operations
can finish before cooperative cancellation is noticed. Input rejected before
state/output mutation does not poison an otherwise open writer.

Cancellation is checked between synchronous operations and before path
publication. An operation already running can complete. If publication has
already happened before cancellation is observed, progress reports that fact
and cleanup leaves the published target intact; cancellation does not roll it
back or promise immediate interruption.

## Multiple datasets, directories, and metadata

The file writer coordinates one namespace for object keys within each directory.
It can add new datasets and named objects throughout the Open phase while
existing dataset schemas stay fixed. Adding a dataset prepares its source-style
class metadata, encoder plans, and required child capabilities before accepting
events for it. Shared declarations must agree; conflicting class/schema/target
declarations are rejected rather than emitting ambiguous metadata.

An opaque dataset handle is scoped to this writer, so append cannot silently
target another file's identically numbered tree. Similar checks apply to
directory/object handles. Names are literal names within explicitly identified
directories; aliases and convenience paths must not invent hierarchy from
stored names. Duplicate names in a directory are errors by default. Any future
intentional key-cycle operation must be explicit; initial write support need
not duplicate the reader's ability to inspect all existing cycles.

UserInfo belongs to its TTree; supported named objects belong to directories.
The writer includes their required codecs/metadata in file completion. Values
must be supplied before their owning metadata is finalized. The exact mutation,
replacement, and object-view interface belongs to the metadata-access decision;
this contract does not reinterpret them as universal file attributes.

The file writer determines coordinated format emission. The caller need not
keep multiple simultaneously borrowed tree writers alive or reconstruct their
directory keys manually. Handle syntax and optional scoped conveniences remain
prototype work, and do not imply concurrent writes through a shared cursor.

## Flush and finalization

Flush closes pending data baskets, updates their internal locators/counts, and
flushes destination buffering while leaving the writer Open. It may produce
small partial baskets when called frequently. It does not publish current
tree/container metadata as a supported checkpoint, finish the file, publish a
path, or request synchronization. It does not reclaim every accumulated metadata
index. Detailed basket sizing and scheduling belong to the pipeline decision.

Finish completes every declared dataset and object before container publication.
For the initial TTree implementation, obligations include:

1. Encode/emit remaining accepted data, including last partial baskets, and
   retain correct entry counts, basket byte sizes, locations, and index ranges.
2. Serialize the final tree/branch objects and attached supported metadata.
   Closing a destination alone is not a substitute for writing tree metadata.
3. Emit coherent required StreamerInfo, directory key lists/headers, allocation
   bookkeeping as required by the chosen valid file profile, and related indexes.
4. Patch final header/locators and appropriate offset-width representations;
   coordinate every seek and complete write through the exclusive destination.
5. Flush pending output and perform any requested pre-publication file sync.
6. For path writers, publish only the completed staged file, then perform any
   requested directory synchronization and report completion.

This is a dependency checklist, not a promise to copy ROOT's exact call order
or allocator/free-list strategy. Finalization may need multiple passes/patches;
its own working memory belongs to the configured accounting. Format-required
objects cannot be omitted because payload flush succeeded. All declared trees,
including empty ones, appear in successfully finalized output.

Finalization is deterministic in accepted contents, declared targets, ordering,
and lifecycle outcome. It does not promise identical physical baskets or file
bytes across configurations/runs: ROOT timestamps/UUIDs and layout choices are
distinct from logical fidelity. The compatibility and performance decisions
define readback and reproducibility checks. No runtime C++ ROOT invocation or
whole-file readback is required to finish a production writer.

## Path publication and replacement

The path convenience creates an exclusively owned unique staging file in the
target's existing parent directory. It writes a new ROOT file there and keeps
the requested final path unpublished until completion. Temporary-file creation
and final no-clobber publication are separate atomicity requirements. A plain
existence check followed by replacing rename does not implement RefuseExisting.

Default publication atomically refuses an existing final target. Replacement
is an explicit option and replaces only at the publication step after successful
file finalization. A supported primitive provides complete-file visibility;
it must not first delete/truncate the old target and leave a gap or partial new
file. Same-directory staging supports a same-filesystem operation. Unsupported
publication guarantees fail explicitly rather than falling back to a racy move
or streaming copy to the final name. Platform primitive details are implementation
work and must be verified for supported platforms/filesystems.

An early existing-target check may avoid wasted work but is not authoritative:
another process can create the target before finish. A resulting final-publication
conflict leaves that existing target intact and yields a finalized-but-unpublished
error. An explicit replacement that publishes successfully cannot promise to
restore the previous target after a later synchronization error.

Before publication, encoding/I/O errors or abandonment can leave only private
staging output. Drop attempts cleanup and cannot report cleanup errors. Explicit
abort reports cleanup failures; retention for diagnosis is opt-in. Errors/receipts
identify any retained staging path. Only owned staging is cleaned up. After
publication, cleanup must never delete the final target, including when directory
sync or staging-name cleanup fails. Temporary artifacts may remain after process
termination; automatic crash scavenging/recovery is not promised.

## Supplied destinations

The low-level writer accepts standard Write + Seek destinations, owned or
exclusively borrowed. It checks their initial length with seek operations and
starts at zero only if empty. A nonempty destination is rejected without format
writes; it is not silently truncated. Independent aliases must not access the
cursor outside the writer's exclusive coordination.

Supplied destinations receive bytes directly. They have no automatic temporary
path, final-name publication, replacement protection, or cleanup/truncation.
Partial output may be externally visible long before finish. The contract
promises ordinary ROOT readback only after successful finalization; no checkpoint
or interrupted-file recovery follows from append/flush.

Finish returns the supplied destination with its completion receipt or failure,
and abort releases it with incomplete-output status. The caller can inspect or
dispose of partial data explicitly. Borrowed destinations return their exclusive
borrow or release it under the equivalent Rust lifetime contract. A synchronization
request additionally requires an explicit supported capability; Write::flush
alone does not provide it. Append-only, nonseekable sinks remain deferred unless
a separate staging strategy is later designed.

The illustrative terminal method shapes are
`finish(self) -> Result<Finished<W>, FinishError<W>>` and
`abort(self) -> Result<Aborted<W>, AbortError<W>>`, where success/error carriers
retain the supplied W as appropriate. Exact error/receipt field exposure is
prototype work. A Rust 1.98.1 compile-only probe checked target return on both
outcomes, with a Drop implementation, for owned Cursor<Vec<u8>> and exclusive
&mut Cursor<Vec<u8>>. Safe Option::take extraction works without Clone, 'static,
or unsafe extraction; negative probes reject direct field moves from a Drop
type and conflicting use of a live exclusive borrow. This establishes lifetime
feasibility rather than cleanup or transaction behavior.

## Durability and completion progress

The useful finish modes are ordinary flushed completion, explicit file sync,
and, for path writers, explicit durable publication. Unsupported synchronization
or publication capabilities are rejected before writing. Standard generic sinks
do not inherit file or directory synchronization merely by implementing Write.

File-sync completion flushes user-space output then requests the backend's file
content/metadata synchronization. Path durable-publication completion additionally
synchronizes the containing directory after successful publication using supported
platform behavior. These are the backend/OS guarantees actually provided; a
single generic flush or file sync is not claimed to persist the final directory
entry. The staging/publish adapter owns the ordering and error reporting.

Finish consumes the writer and reports achieved stages. Successful receipts
include the declared datasets' entry counts, final output extent, target format,
and achieved durability/publication information; exact fields are provisional.
Failures preserve the original cause and distinguish at least:

| Outcome | What callers can conclude |
| --- | --- |
| Incomplete staged or direct output | Finalized readback is not promised; cleanup/inspection only |
| Finalized but path unpublished | Completed private output may exist; requested target was not published |
| Published, requested later sync not confirmed | A finalized target is visible; do not treat the error as absence or retry the whole write |
| Published, later cleanup failed | The finalized target remains; an owned staging artifact may also remain |

Progress separates file finalization, path publication, and synchronization.
Direct-destination errors also identify output mutation/extent when known;
"not path-published" never means direct bytes were invisible. A failed final
sync does not prove that no data reached storage, but the requested guarantee
is unconfirmed. No normal append/finish retry is offered after terminal finish.
Any future retry of only publication or synchronization needs a separately
specified interface and is not implied by returning the destination.

## Memory limit and resource failures

Writer configuration exposes a finite accounted working-memory limit. It covers
writer-controlled payload buffers, retained/copied input, codec scratch through
the execution context, compression buffers, schemas/metadata caches, directory
keys, basket indexes, and finalization work. Caller-owned input and destination
storage are separately described; retaining caller input under writer ownership
does not hide its pinned allocation from accounting. OS caches and arbitrary
third-party code outside the declared allocation contract are not represented
as a hard process-RSS guarantee.

Large batches can be subdivided internally without changing accepted event order.
An individual required operation that cannot fit yields a resource-limit error;
the limit is not silently raised. Limits and known input incompatibilities
should be checked before mutation where possible, but later metadata growth or
codec/output errors can still fail after earlier bytes were emitted and poison
the writer under the lifecycle rule.

Every branch's basket metadata grows with written baskets. Flush can reuse
payload buffers without reclaiming those indexes, and completion must serialize
the indexes too. This design does not claim arbitrarily large files fit a finite
budget by streaming payload alone. The pipeline decision must choose accounting,
growth admission, finalization reservations, and any spool/spill strategy.
Custom codecs participate through declared checked storage/context contracts;
interface signatures alone cannot account for arbitrary hidden allocations.

Nominal basket sizes, batch partitioning, compression concurrency, scratch reuse,
spilling, and oversized-event policy details remain pipeline work. Configuration
must distinguish format/layout targets from resource limits and explain resulting
resource errors without misclassifying them as malformed source data.

## Illustrative workflows

Names and exact types below are design sketches, not runnable crate definitions.
The output schemas/mappings explicitly declare real source-style names, target
class versions, and required nested encodings. The writer does not infer them
from a Rust struct's native memory layout.

### Path writer with two datasets and named metadata

```rust
let options = WriterOptions {
    memory_limit: MemoryLimit::bytes(64 * 1024 * 1024),
    replace: ReplacePolicy::RefuseExisting,
    durability: Durability::Published,
    ..WriterOptions::default()
};
let mut writer = PathWriter::create("events.root", options)?;
let directory = writer.add_directory(writer.root(), b"analysis")?;
let events = writer.add_tree(directory, b"Events", event_target)?;
let summary = writer.add_tree(directory, b"Summary", summary_target)?;

for input in input_batches {
    writer.append(events, event_mapping.bind_columns(&input?)?)?;
}
writer.append(summary, summary_mapping.bind_rows(&summary_rows)?)?;
writer.write_object(directory, b"run_description", description_target, &description)?;
writer.flush()?; // Data flush; the final pathname remains unpublished.
let completed = writer.finish()?;
consume_receipt(completed);
```

An empty declared Summary tree would also be included if no rows were appended.
The 64 MiB number is an example user-selected budget, not a performance target
or a claim that every admitted event fits it. Durable publication is an explicit
stronger request rather than the default finish policy. Metadata attachment
syntax and exact borrowing of input bindings remain prototype/metadata work.

### Owned supplied destination

```rust
let mut writer = FileWriter::new(
    std::io::Cursor::new(Vec::<u8>::new()),
    options_for_generic_sink,
)?;
let events = writer.add_tree(writer.root(), b"Events", event_target)?;
writer.append(events, event_mapping.bind_columns(&batch)?)?;

match writer.finish() {
    Ok(finished) => consume_bytes(finished.destination.into_inner()),
    Err(error) => {
        let (progress, cause, partial_destination) = error.into_parts();
        inspect_failure(progress, cause, partial_destination.into_inner());
    }
}
```

The Cursor-backed output Vec is destination storage, separately identified from
the writer's working-memory budget. This example requests ordinary flushed
completion; it does not pretend an in-memory sink provides filesystem durability.
An exclusively borrowed sink is another supported ownership form.

### Late publication error

```rust
match path_writer.finish() {
    Ok(receipt) => report_complete(receipt),
    Err(error) if error.progress().path_published() => {
        report_visible_output_with_incomplete_guarantee(error);
    }
    Err(error) => report_unpublished_or_incomplete_output(error),
}
```

For example, finalization/file sync and publication can succeed before parent
directory sync fails. The final file must remain visible; neither cleanup nor
blind retry removes/replaces it. An existing-target conflict instead reports
that the newly finalized staging file was not published.

## Format-specific follow-on boundaries

TTree finish writes baskets and complete tree/branch/container metadata. RNTuple
later has its own dependency: pages/clusters, footer, then anchor/container
publication. Its footer/anchor requirements fit the distinction between payload
flush and completed dataset/file, but are not implemented by reusing TTree
basket rules or claiming identical metadata mutability. RNTuple support and
schema evolution remain its dedicated decision.

The first milestone does not promise autosave checkpoints, live readers of
unfinished files, crash recovery, or updates to existing ROOT files. New-file
replacement is a pathname policy; it is not in-place modification of an old
ROOT container. These boundaries do not remove the explicit error/progress
information supplied for interrupted attempts.

## Established constraints

The initial destination supports Write + Seek and is owned or exclusively
borrowed. Partial writes can leave a prefix; the byte interface provides no
rollback. Flush and optional backend durability synchronization are distinct.
Only finalized, self-contained TTree output is promised in milestone one;
unfinished-file recovery and existing-file modification remain deferred.

Encoder plans already declare output schemas, child versions/layouts, required
StreamerInfo, and separate write capabilities. Writer input may use compatible
columns or explicitly constructed rows. Missing required fields are not supplied
implicitly.

TTree baskets, branch/tree metadata, directory records, StreamerInfo, and file
indexes/header have separate roles in completion. Closing payload baskets alone
does not finish the file. Per-branch basket-index metadata grows as baskets are
added and must be accounted for, not excluded from a bounded-memory claim.

## Completion and follow-on decisions

The new-file writer contract is resolved. The ergonomic prototype will test writer handles,
finish/abort result ownership, and input-binding syntax. Pipeline decisions must
resolve actual allocation/accounting/spilling and finalization reservations;
metadata decisions settle attachment/mutation interfaces; interoperability gates
verify finalized output and failure behavior. No production writer or fixtures
were added during this session.

## Related decisions

- [Writer lifecycle facts](../research/writer-lifecycle-facts.md).
- [Local I/O contracts](local-io-contracts.md).
- [Milestone-one compatibility](milestone-one-compatibility.md).
- [Streamer contracts](streamer-codecs.md).
- [Projected batch access](projected-batch-access.md).
- Pipeline accounting: [Choose the bounded-memory TTree reading and writing pipeline](https://github.com/denehoffman/froot/issues/12).
- Metadata ergonomics: [Design UserInfo, named-object, and user-metadata access](https://github.com/denehoffman/froot/issues/10).
- RNTuple execution: [Define the RNTuple milestone and format-specific design boundaries](https://github.com/denehoffman/froot/issues/14).
