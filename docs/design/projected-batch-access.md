# Projected event-batch access — discussion draft

Decision ticket: [Design typed and dynamic projected event-batch access](https://github.com/denehoffman/froot/issues/7).

The user confirmed the shared understanding and approved the documentation
commit on 2026-10-11. The canonical decision is the
[resolution comment](https://github.com/denehoffman/froot/issues/7#issuecomment-6116451023).
This document is its local design asset. Interface names are illustrative;
the ergonomic prototype will test the exact signatures. No production
implementation is included.

## Confirmed direction

- Prepare a reusable read plan that resolves selected logical fields and
  validates requested types before event reading. Cache bindings and include
  required counters, offsets, or parent-object dependencies automatically.
  Runtime corruption and unexpected encodings can still produce errors.
- Return immutable batches owning decoded storage, with shared buffers where
  useful, through a standard fallible iterator. Views borrow their batch;
  callers can retain a batch while advancing the reader. Retention pins memory
  and must count toward the later total memory-budget policy.
- Provide both bulk column views and borrowed event views over the same batch.
  View creation should avoid per-event owned-object materialization.
- Bind user-defined Rust views through traits, with optional derive convenience.
  A typed mapping selects/interprets logical fields. Physical ROOT serialization
  support remains the separate responsibility of streamer codecs.
- Preserve enclosing collection axes, ordering, fixed dimensions, and optional
  slots when projecting a member. Unselected fields are explicitly unavailable,
  not null or default values. Complete-object construction requires its needed
  fields or explicitly supplied defaults.
- Finish decoding selected source data before yielding a batch. Its views
  perform no hidden file I/O; retained batches survive reader advancement or
  destruction. Explicit conversions can still fail, including UTF-8 checks on
  byte strings.
- Reject the current batch on a read/decode failure, report contextual field and
  entry information when known, and stop the default read iterator. Earlier
  batches remain valid. Explicit post-read conversion errors affect that
  operation. Memory-budget pressure and recovery policy remain a pipeline
  decision rather than being classified as malformed input.
- Explain a prepared projection's physical requirements, including counters,
  offsets, and enclosing-object dependencies. A logical member selection can
  require fetching a whole compressed basket or decoding an unsplit parent.
  Offer format-specific layout inspection alongside the shared batch interface.
- Expose columns according to their logical structure. Contiguous native
  primitive storage can offer a borrowed slice; sequence views expose offsets
  and elements, optional views preserve validity, and record views expose
  members. A record column does not imply a native Rust struct slice.
- Keep borrowed view binding separate from explicit owned-object conversion.
  Bind a mapping's required fields once. Owned construction can perform checked
  conversions. Writer input must satisfy its target's required fields; missing
  projected members are never silently supplied.
- Retain dataset entry positions independently of batch-local row indexes and
  collection indexes. A contiguous batch for entries 100..200 maps local row 0
  to entry 100. Sparse TClonesArray slot indexes remain intact within each event.
- Select exact stored names or navigate explicitly through discovered schema
  members, then resolve selections into checked handles. Any shorthand must be
  unambiguous against that schema. User mappings can provide explicit aliases.
- Bind and validate typed columns against a concrete batch once before ordinary
  row iteration. Dynamic lookups, arbitrary indexing, and explicitly requested
  conversions remain checked operations.

## Schema selection and partial values

Selection follows the actual file schema, including explicit base subobjects and
member identities. It does not infer hierarchy from punctuation, assume that
ROOT split-branch names encode a complete member path, or invent names such as
`energy` for a class whose stored member has a different name. Registered codecs
can supply a logical interpretation when automatic metadata is insufficient;
their declarations remain distinct from caller-chosen aliases.

The canonical selector identifies a discovered schema field. Exact-name lookup
and explicit navigation into record members, bases, and collection elements
produce those selectors. Name handling must preserve source bytes; a UTF-8
convenience form is not the only way to select a field. For example, exact-name
lookup of a branch named `a.b` differs from looking up `a` and navigating to its
member `b`. Ambiguous shorthand is rejected rather than guessed.

Preparation resolves selectors into handles checked against the source schema
and plan. Batch access checks handle compatibility and selected-field presence;
foreign handles return an explicit error. Typed batch binding performs those
checks once and retains direct child-column views for row access. Opaque handles
do not rely on an unchecked integer index supplied by the caller. Schema node
identity, source class identity/version/checksum, and selected-field availability
remain inspectable; a partial record never pretends to be a complete source
object.

Selecting a member through `Sequence(Optional(Record))` retains the sequence
offsets and object validity around that member. It does not flatten events,
compact empty slots, or conflate an absent object with a present object whose
member is absent. Fixed dimensions remain fixed. Required counters and other
structural dependencies are interpreted even if they were not requested as
user-visible values. Their appearance in the explanation does not silently add
them to the public projection.

Writing a complete source object or constructing a Rust value requires the
target mapping's declared inputs. These can differ from every source member:
a target codec may explicitly construct a base subobject, for example. A missing
input is an error unless the caller or target mapping explicitly supplies it.
Selecting only a TLorentzVector energy member does not implicitly supply momentum
or promise that the complete original object can be reproduced.

## Batch storage, coordinates, and views

An event-batch reader has the ordinary shape
`Iterator<Item = Result<EventBatch>>`. Each yielded batch owns or retains all
buffers and descriptors needed to use it. It does not borrow reusable reader
storage or depend on a live file/source adapter for subsequent inspection.
Row iterators borrow this immutable batch and may yield multiple simultaneously
live views. Keeping those views requires retaining their batch.

The batch identifies its dataset and contiguous entry range. Dataset entry
coordinates use the wide entry domain, while batch-local and child-array indexes
use checked in-memory indexes. Element coordinates and offsets belong to their
own collection axis; they are not event indexes. A slot iterator for a sparse
TClonesArray yields an optional element at every serialized slot, preserving
holes and trailing empty slots. Callers may explicitly filter occupied slots,
but that is a transformation rather than the default collection interpretation.

Primitive, byte-string, record, fixed-array, sequence, optional, variant, and
reference views follow the shared structural vocabulary. Typed and dynamic
access refer to the same selected buffers. Primitive views can offer a native
slice when storage is contiguous, correctly aligned, and already represented
in the requested type. Otherwise they retain a general column interface; a
slice fast path is optional. Sequence views expose offsets and element views,
optional views expose validity, and record views expose member columns. No
generic record view is presented as `&[UserStruct]`.

Reference views preserve context-local identity and available runtime target
class information. Any target access borrows retained batch-owned context and
performs no hidden source read. An unresolved or unselected target is explicitly
unavailable, not a null reference. Handles from different object contexts are
not interchangeable; native pointer addresses are never the value identity.
Persistent TRef resolution and cyclic values are still outside milestone one.
The exact handle representation belongs to the codec/pipeline interfaces.

Bulk views and row views avoid automatic per-event owned payload allocation.
This is not a zero-copy file-decoding claim: decompression, byte-order changes,
codec work, and decoded-buffer construction can copy or allocate. Sharing a
buffer avoids copying its payload when retaining it, but can pin an allocation
larger than the selected view. Total accounting and scheduling policy belong to
the pipeline decision. Thread transfer follows normal Rust Send/Sync bounds;
it does not require every source adapter or custom mapping to be thread-safe.

## Typed mapping seam

Typed mappings describe a Rust view of the logical data, not a ROOT wire layout.
Their required fields are collected during plan preparation. Batch binding
checks the resolved handles, required field presence and shapes, and any promised
value-level interpretation before exposing ordinary typed rows. Reader-produced
batches already establish structural validity such as child lengths, offsets,
and validity consistency. Schema checks alone cannot prove that later bytes are
valid UTF-8 or fit a narrowed numeric type.

This illustrative trait separates schema binding, batch-column binding, and
lightweight row construction:

```rust
pub trait EventMapping {
    type Binding;
    type Columns<'batch>;
    type View<'batch>;

    fn bind(
        schema: &Schema,
        projection: &mut Projection,
    ) -> Result<Self::Binding>;

    fn bind_batch<'batch>(
        binding: &Self::Binding,
        batch: &'batch EventBatch,
    ) -> Result<Self::Columns<'batch>>;

    fn view<'batch>(
        columns: &Self::Columns<'batch>,
        row: usize,
    ) -> Self::View<'batch>;
}
```

The typed row iterator calls `view` only for validated in-range rows of the bound
columns. Its result borrows retained batch storage, not the temporary binding,
column wrapper, or iterator. A row view may contain scalar values, borrowed
subviews, or both. The mapping must uphold its declared binding contract;
trait shape alone cannot prevent incorrect user code or panics. General random
row access checks bounds, and arbitrary dynamic field access still validates
handles.

A temporary column wrapper cannot own a newly converted buffer and lend it as
if it belonged to the original batch. Conversions needing owned storage require
a retained owner with the appropriate lifetime, such as transformed batch
storage or a separate owning result. Pure checked interpretations, such as a
validated UTF-8 borrow of existing bytes, need not allocate a new payload.

Optional derives can generate the same binding and view logic, using explicit
field selectors and aliases. They must not implicitly deserialize a fresh owned
struct for every row. Explicit owned conversion is a separate fallible operation
(for example, a suitable TryFrom implementation), so allocation, narrowing,
text validation, and defaults remain visible. Physical class/version dispatch
and input/output codecs remain separate extension points. No new public trait
for every dataset, column, or format is required by this decision.

## Representative workflows

The following examples are interface sketches, not runnable crate APIs. Names
and helpers will be tested in the ergonomic prototype. The named fields shown
belong to the example file; callers discover or explicitly configure their
actual file's schema rather than relying on a universal ROOT naming convention.

### Dynamic partial projection

```rust
let dataset = file.dataset_named(b"Events")?;
let schema = dataset.schema();
let p4 = schema.field_named(b"p4")?;
let energy = p4.member_named(b"fE")?; // This example's TLorentzVector member.
let hits = schema.field_named(b"hits")?;
let hit_energy = hits.element()?.member_named(b"energy")?;

let plan = dataset.prepare([energy, hit_energy])?;
let energy_key = plan.handle(energy)?;
let hit_energy_key = plan.handle(hit_energy)?;
inspect(plan.explain());

for result in plan.batches()? {
    let batch = result?;
    let energies = batch.column(energy_key)?.primitive::<f64>()?;
    let hit_energies = batch.column(hit_energy_key)?.sequence()?;
    for row in 0..batch.len() {
        consume(batch.entry_at(row)?, energies.get(row)?, hit_energies.get(row)?);
    }
}
```

Here `hit_energies` retains one list per event. A nullable collection or element
would retain its extra optional layer. A primitive field such as an event number
uses the same column binding with its original integer width. Selecting that
field as a different numeric width requires an explicit conversion policy.

### Typed TLorentzVector and sparse slots

```rust
let plan = dataset.prepare_as::<AnalysisMapping>()?;
for result in plan.batches()? {
    let batch = result?;
    let events = batch.view_as::<AnalysisMapping>(plan.binding())?;
    for event in events.rows() {
        consume_energy(event.p4().energy());
        for (slot, particle) in event.clones().slots().enumerate() {
            match particle {
                Some(particle) => consume_slot(slot, particle.p4().energy()),
                None => consume_empty_slot(slot),
            }
        }
    }
}
```

AnalysisMapping explicitly binds the example's declared TLorentzVector members
and clone-element schema. Its ergonomic `energy()` accessor is a caller-facing
alias; it does not rename the stored schema. A momentum view can bind the nested
TVector3 components using their actual source members. Slot emptiness follows
the admitted source encoding, including objectwise sparse clones in milestone
one. This example does not expand sparse compatibility to other encodings.

### Explicit writer input

```rust
let rows = batch.view_as::<AnalysisMapping>(read_plan.binding())?;
let owned: Vec<OutputEvent> = rows.rows()
    .map(OutputEvent::try_from)
    .collect::<Result<_>>()?;
writer.append(output_mapping.bind_rows(&owned)?)?;

// A separate path can bind compatible batch columns directly.
writer.append(output_mapping.bind_columns(&batch)?)?;
```

These are alternatives: callers choose explicit owned construction or compatible
column input. Writer input checks its target's fields, event/child counts,
shapes, and encoding capabilities. It does not require a per-event owned
intermediate, invent missing members, or infer the wire layout from Rust memory.
Binding retains or borrows input buffers under explicit Rust lifetimes; append
consumption, writer buffering, and failure/finalization behavior remain the
writer and pipeline decisions. The example's owned row type supports the chosen
view lifetime, rather than assuming every mapping has a universal TryFrom impl.

## Preparation, errors, and physical explanation

Preparation rejects missing/ambiguous selectors, incompatible requested shapes,
and known unsupported required encodings. Capability checks apply to the
requested interpretation, not merely a known class name. Unrelated unsupported
fields do not prevent a safe projection, but unsupported structural dependencies
can. Error timing follows available information: later corruption, unavailable
runtime class/version dispatch, and value-level validation can fail while
reading or binding the batch.

The default reader returns one error for a failed read/decode batch and stops.
No partial selected batch is published, and no malformed event is silently
skipped. Context includes dataset, available field/entry coordinates, source
range, and decode stage without inventing a location that cannot be known.
A dynamic-to-typed bind or explicit post-read conversion can fail without
invalidating the original successfully decoded batch. Typed readers perform
their promised binding/validation before publication. Budget pressure, timeouts,
and cancellation keep their own causes; their control policy is not silently
settled by this malformed-input rule.

The plan explanation distinguishes selected logical fields, hidden structural
dependencies, physical branches/columns where known, enclosing decode units,
and pruning limitations. Exact I/O bytes, allocations, or performance are not
promised without runtime measurement. Source format, class versions, and
physical layout inspection remain available alongside the common access path.
This is important for unsplit objects and compressed baskets now, and for
RNTuple fields requiring multiple physical columns later.

## Constraints established by research

An ordinary Iterator can return independently owned batches. A row iterator can
borrow externally retained immutable batch storage for its entire lifetime.
By contrast, a view borrowing reusable reader storage from each mutable advance
requires a lending operation and restricts subsequent reader advancement.

Separate record columns cannot generally be exposed as a native Rust struct
slice. Typed record views can gather field access through bindings; owned Rust
structs require explicit materialization when their layout/storage is desired.
Avoiding view allocation is distinct from avoiding decoding/decompression copies.

## Completion and follow-on boundaries

The projected-access contract is resolved. The ergonomic prototype will
validate exact method/derive
syntax and usable lifetime diagnostics. Codec/version dispatch, writer
lifecycle, retained-memory policy, physical scheduling/chunking, and RNTuple
format-specific execution remain the existing follow-on decisions. This
document establishes their access requirements rather than implementing them.

## Related decisions and evidence

- [Shared type model](type-model.md).
- [Compatibility contract](milestone-one-compatibility.md).
- [Byte-source contracts](local-io-contracts.md).
- [Batch-view lifetime facts](../research/batch-view-lifetime-facts.md).
- Codec and version dispatch: [Design extensible streamers and class-version dispatch](https://github.com/denehoffman/froot/issues/8).
- Retained-memory accounting and scheduling: [Choose the bounded-memory TTree reading and writing pipeline](https://github.com/denehoffman/froot/issues/12).
- Writer lifecycle: [Define incremental new-file writing and finalization semantics](https://github.com/denehoffman/froot/issues/9).
- Representative ergonomic validation: [Validate batch and streamer ergonomics with a throwaway prototype](https://github.com/denehoffman/froot/issues/13).
