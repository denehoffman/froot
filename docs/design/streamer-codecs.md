# Streamer codecs and class-version dispatch

Decision ticket: [Design extensible streamers and class-version dispatch](https://github.com/denehoffman/froot/issues/8).

The user confirmed the shared understanding and approved updating, committing,
and pushing these documents on 2026-10-11. The canonical decision is the
[resolution comment](https://github.com/denehoffman/froot/issues/8#issuecomment-6117104112).
This document is its local design asset. Names and helper signatures are
illustrative; the ergonomic prototype will test their exact form. No production
implementation is included.

## Confirmed direction

- Use an explicitly supplied registry with standard codecs available by default
  and caller-provided additions. Freeze selection configuration when preparing
  a plan. Reject conflicting registrations unless the caller explicitly asks
  for an override; do not rely on process-global mutable selection state.
- Match the source representation: stored class identity, available class
  version/schema information, and actual encoding. ROOT release and requested
  Rust type do not identify the wire representation. Nested and base classes
  resolve their own representation. Unsupported versions do not silently use
  the nearest known codec.
- Treat decoding and encoding as separate capabilities. Reading a historical
  representation does not imply writing it. Writing selects a documented target
  class version and layout, then validates its inputs. Standard-target helpers
  can choose that target, but their choice remains inspectable.
- Explicitly registered codecs take precedence for representations they claim.
  A registration may declare a class family custom-only, so unsupported family
  versions do not fall back to metadata. A decode failure never starts a trial
  of other codecs.
- Enable metadata-driven interpretation by default for supported conventional
  encodings of unfamiliar classes, with a strict mode requiring explicit
  approval of unfamiliar classes. Validate framing and structures and reject
  known custom requirements. This mode assumes metadata describes the payload;
  it cannot universally detect undisclosed arbitrary custom encoding.
- Resolve schemas using all available version, checksum, member, and base
  information. Return an ambiguity error when incompatible interpretations
  remain. Known legacy checksum equivalences require explicit declarations;
  missing information never means selecting the newest schema.
- Provide shared checked helpers for framing, nested dispatch, object/class
  reference bookkeeping, and common-buffer construction. Custom codecs express
  their actual byte sequence using this machinery. Helpers are transport-aware
  rather than imposing objectwise headers on memberwise or split data.
- Prepare reusable codec execution plans before processing values. Resolve
  schema and nested dependencies once, and declare objectwise, memberwise, and
  split capabilities independently. One mode's support does not imply another.
- Permit a projection to require whole-object parsing, but explain that cost and
  expose only requested values. Skipping an unselected member must preserve
  framing, counters, and reference bookkeeping. Whole-object parsing does not
  require materializing an owned Rust object per event.
- Decode the stored representation while retaining source identity. Logical
  schema evolution is explicit: renames, defaults, numeric narrowing, and
  adapting older fields to an application schema require requested mappings.
  Do not automatically execute ROOT's C++ schema-evolution code.
- Encoder plans declare target class/version, required StreamerInfo, base/member
  descriptions, and child representations. The framework coordinates metadata
  emission and checked framing. Reject preparation when a required child has
  no encoding capability, even if it can be decoded.
- Use separate decoder and encoder factories, each preparing reusable execution
  plans. Registration/planning may use trait objects without requiring a boxed
  Rust payload per event. An external implementation can supply either side or
  both through ordinary registration.
- Keep mutable execution state in explicit contexts. Prepared plans retain
  reusable schema/binding information; contexts carry cursors, reference maps,
  and scratch buffers. Parallel use follows appropriate Rust thread bounds
  rather than mandatory bounds on all custom implementations.
- Validate required row counts, child lengths, offsets, validity, and reference
  context consistency before publishing codec-produced batches. Failed working
  buffers are discarded or reset before reuse. Previously published immutable
  batches remain valid.

## Registration and source identity

A reader/writer configuration supplies a registry, with a standard registry
constructor and explicit caller additions. A prepared plan retains the frozen
selection information it needs rather than borrowing a temporary registry or
consulting mutable process-global registration state during row access. Later
registry changes require a new preparation; existing plans do not change.

A registration declares the source class family, representation constraints,
provided decode/encode capabilities, and whether that family requires registered
custom interpretation. Constraints can use on-file versions, available schema
checksums/descriptions, and transport modes. Source names remain exact names;
aliases or known equivalent spellings require explicit declarations. A Rust
TypeId, latest ROOT release, or requested row type is not a wire discriminator.

Conflicting registrations are rejected without explicit override instructions.
Do not use insertion order or silently rank two overlapping custom codecs.
Within a resolved registration, a plan can dispatch explicitly declared version
or schema alternatives. A decode failure is terminal for that operation: it is
not a signal to try another representation against already consumed bytes.

Registered interpretation wins for what it claims. A custom-only family blocks
metadata fallback for unsupported family members; this is useful when a future
class version still exposes plausible StreamerInfo but changes handwritten byte
logic. A registration limited to specific representations may instead allow
unclaimed representations to use normal metadata rules. That distinction is
explicit configuration rather than inferred from the existence of one codec.

The registry retains observed on-file identifiers separately from the resolved
schema node/plan identity. Availability matters: an absent checksum is not zero,
and a missing version is not the latest known version. Same-name/same-version
schemas may require member/base descriptions or checksum context to distinguish
them. If incompatible candidates remain, return an ambiguity error. Known
legacy checksum equivalences are declared compatibility knowledge; arbitrary
checksum mismatches are not ignored. A checksum describes a class schema, not
the executable semantics of its custom streamer or the integrity of its data.

## Automatic metadata interpretation

For a conventional supported encoding, a metadata-driven factory compiles the
file's StreamerInfo and actual branch/collection context into the same schema
and buffer plans used by registered codecs. New automatically streamed classes
compose the shared shapes without adding a class-specific core enum variant or
requiring a native Rust struct. Inheritance and nested classes use explicit
source identities rather than guessed branch naming conventions.

Automatic interpretation is enabled by default. Its premise is that the payload
uses the conventional encoding described by supported metadata. Structural
validation, recognized feature checks, and byte-count completion are necessary
but cannot universally prove that an unknown C++ function encoded those bytes
with those meanings. Known custom requirements and ambiguous interpretation are
rejected. Strict mode requires explicit caller approval of unfamiliar classes;
it does not make unknown encoding semantics inferable. Standard known class
knowledge and registered codecs make that approval unnecessary for their
declared representations. No arbitrary C++ streamer or schema callback executes.

Standard registered families follow their published compatibility coverage.
Families with known custom/historical semantics can require registered support
outside admitted representations; visible metadata does not silently extend
milestone-one coverage to older or future built-in versions.

Codec selection and its basis are inspectable: registered interpretation,
metadata-derived interpretation, available source identity, missing information,
required children, and unsupported capabilities. Discovery may retain schema
descriptors without granting a decode or encode capability. An unsupported
object is not represented as null, a default value, or a guessed latest class.
Raw inspection is not a promise that opaque bytes can safely be relocated or
rewritten, especially when reference offsets or file addresses are involved.

## Transport and nested dispatch

Objectwise, memberwise, and split transport are separate capability inputs.
An objectwise codec that decodes one record cannot be looped to interpret
memberwise data, where one member's values precede another's. Split columns may
have no object envelope at all. TClonesArray's collection transport and contained
class/version selection are distinct from that element's logical record shape.

Class identity can come from context or class tags. Version/checksum information
can come from a standard envelope, a collection selector, branch descriptors,
or supported source metadata. Contexts preserve where that evidence came from.
Ordinary objectwise headers need not carry a checksum; historical or custom
classes need not use a uniform version/count header. A provider declares its
framing/selector requirements. A known standard envelope can be parsed with
shared helpers before selecting a version body plan. If the selector is only
available during execution, the frozen provider handles its explicitly admitted
alternatives and can reject an unexpected runtime representation. Registration
may establish custom framing knowledge; froot does not blindly parse every
payload as a standard header to discover its version.

Nested objects and bases select their own actual representation. They do not
inherit the outer class's version. Shared nested dispatch reuses the proper
serialization context and standard helpers. A custom parent may explicitly
encode a child differently from conventional nested streaming; that special
route is part of the parent's declared wire contract, not an implicit rewrite
of the child's standard codec. Dependencies known at preparation are resolved
then; runtime class/version alternatives still receive contextual checks.

Recursive schema definitions are graph references, not instructions to recurse
forever during preparation. Preparation resolves node dependencies as a graph
and rejects unsupported value cycles according to the compatibility contract.
Cache entries must include resolved source schema and relevant transport,
projection, registry, and policy information; class name alone is not a safe
cache key. Cache layout and eviction belong to the pipeline design.

## Execution contexts and checked construction

The engine fetches and decompresses physical data; a codec receives the relevant
bounded input and mutable execution context, not unrestricted responsibility
for file traversal. Shared helpers handle primitive byte order, checked lengths,
framing where applicable, version selectors, nested dispatch, and object/class
maps. A codec expresses the actual custom sequence of operations. A lower-level
bounded byte read remains possible for a genuinely custom encoding; it does
not bypass output validation or create native pointer identities.

Decode contexts carry input cursors, reference bookkeeping, scratch storage, and
error location information. Encoding has corresponding checked output and
reference contexts. A prepared plan retains reusable interpretation metadata
and bindings. Mutable per-execution state is explicit, so it cannot accidentally
leak between reads or change a published batch. Send/Sync bounds are required
where a chosen parallel pipeline needs them; the extension traits do not impose
them on all implementations. Trait shape alone cannot enforce correct custom
code or rule out interior mutation.

Reference-map scope follows the actual serialized buffer/reset protocol. It is
not automatically the batch, the entire file, or a fresh context for every nested
object. Helpers preserve aliases, null references, runtime target class, and
context-local identity within admitted scope. Retained batch contexts keep
selected reference data alive; resolving a view performs no new source I/O.
Persistent TRef resolution and cyclic values remain deferred. Unsupported graph
behavior produces an explicit capability error rather than fabricated values.

Codecs append to builders for the declared shared shapes. Primitive buffers,
record children, offsets, fixed dimensions, and optional slots use the common
builder machinery. One custom class does not add another core value variant.
Objectwise bytes can be processed a record at a time directly into child
buffers; a codec need not allocate an intermediate owned Rust object.
Memberwise or split plans can bind/append bulk columns directly when supported.

Before publication the engine validates projected row extent, required child
lengths, offset bounds and monotonicity, fixed dimensions, validity/tag consistency,
and reference-context relationships. Successful framing must consume the
declared extent when the encoding supplies one. Extra framing bytes, truncation,
unexpected selectors, and malformed counts are errors unless that encoding
explicitly declares their meaning. Unsafe custom code cannot be made correct
merely by a safe trait definition; validation establishes the shared structural
contract, not arbitrary producer semantics.

A failed decoder may have partially appended working buffers. These are never
published and must be discarded or correctly reset before reuse. Errors retain
the registered interpretation and available class/version/schema, transport,
field/entry/source location, and stage context. They do not silently invoke a
different codec. Encoding can also fail after producing a prefix; codec helpers
do not promise rollback of destination writes. Finalization and writer failure
states remain the writer decision.

## Projection and schema evolution

Preparation receives the requested logical fields and computes required physical
and structural dependencies. A codec explains whether it can prune members,
must parse and discard unselected values, or needs a whole enclosing object.
Exposed buffers contain the selected values and necessary enclosing collection
axes/validity; hidden dependency reads do not expand the public projection.
Skipping bytes is only valid when it preserves framing, counters, nested
semantics, and reference bookkeeping. There is no generic skip for arbitrary
unknown custom serialization.

Decode plans preserve source class identity and schema while producing their
declared logical interpretation. Serialization-specific transformations such as
decoding a packed number must have declared semantics and source provenance.
They do not silently perform application-schema evolution. Renames, supplied
defaults, numeric narrowing, and adapting old logical fields to a new application
shape are explicit mappings after decoding, or explicitly requested prepared
transformations. Original source descriptors remain available in either case.
An interpretation cannot invent absent fields and claim they were stored.

## Illustrative trait contracts

Separate factories prepare reusable decoder/encoder plans. Shared request,
input, context, and builder types carry the contract rather than creating public
traits for each class or every primitive operation. This shape is intentionally
different from requiring all codecs to implement read and write methods that
return Unsupported for half their interface, or using native Rust object types
as the registry key.

```rust
pub trait DecoderFactory {
    fn prepare(&self, request: &DecodeRequest<'_>)
        -> Result<Box<dyn DecodePlan>>;
}

pub trait DecodePlan {
    fn output_schema(&self) -> &Schema;
    fn dependencies(&self) -> &Dependencies;
    fn decode(
        &self,
        input: &mut DecodeInput<'_>,
        output: &mut ArrayBuilder,
    ) -> Result<()>;
}

pub trait EncoderFactory {
    fn prepare(&self, request: &EncodeRequest<'_>)
        -> Result<Box<dyn EncodePlan>>;
}

pub trait EncodePlan {
    fn input_schema(&self) -> &Schema;
    fn target(&self) -> &EncodeTarget;
    fn dependencies(&self) -> &Dependencies;
    fn encode(
        &self,
        input: &ArrayView<'_>,
        context: &mut EncodeContext,
        output: &mut PayloadWriter<'_>,
    ) -> Result<()>;
}
```

DecodeInput includes the checked transport input and execution context; it is
not always a single object cursor. Preparation requests include the applicable
source/target descriptors, mode, projection or required inputs, frozen registry
resolver, and policy. Registration/prepare results expose target metadata and
capability descriptions in addition to these minimal execution methods; their
exact carrier types remain prototype work.

EncodeTarget exposes the class/version, transport, and metadata declarations
that will be emitted, including explicit child targets. Those declarations are
part of the prepared plan, not guessed later from a Rust input struct.

Plans own or retain the metadata they use rather than borrowing temporary
requests. The default boxed trait-object bound in this sketch is 'static; it
does not mean that a plan is kept forever. Temporary input/array borrows at
execution require no GAT. The factory/plan shape compiled as trait objects on
Rust 1.98.1 with independent successive input lifetimes, including a non-Send
plan. A negative probe rejected returning a plan borrowing a temporary request.
These checks establish Rust feasibility, not bounds checking or performance.

A convenience registration can pair the two factories without making symmetry
mandatory. Built-in and external factories cross the same extension seam;
implementation optimizations behind it can specialize bulk loops and avoid
per-value allocation. The framework must not require a new boxed payload for
every event. Exact method names, lifetimes of input carriers, derives, dispatch
granularity, and diagnostic usability belong to the ergonomic prototype and
pipeline decisions.

| Trait arrangement | Consequence |
| --- | --- |
| One codec trait with read and write methods | Simple registration, but read-only and write-only implementations need unsupported methods or optional hooks |
| Native Rust type as the per-value serialization contract | Convenient owned values, but couples physical support to Rust materialization and does not provide the common dynamic/bulk path by itself |
| Separate factories and execution plans | Independent read/write capabilities, reusable bindings, and one shared buffer path; preparation adds a small explicit layer |

The third arrangement is selected. Pairing factories remains a convenience for
classes that support both directions rather than an obligation on every codec.

## Output declarations

An encoder preparation names an inspectable target class/version and transport,
the required source-style class metadata/StreamerInfo declarations, explicit
bases and members, and each nested encoding dependency. For custom encodings,
StreamerInfo describes the declared class schema; it is not misrepresented as
a full specification of the custom byte sequence. The codec's wire contract
supplies that missing knowledge.

The framework coordinates coherent metadata declarations and applicable
framing. Conflicting target declarations, unsupported children, or missing
required input fields fail preparation or input binding as soon as they are
known. Actual malformed values or output failures can still fail execution.
Metadata emission order and finalized-file publication remain the writer
decision. Knowing how to read a class never automatically grants write support
for its encoding or an old version. No default promotion to the most recent
available registered version occurs.

## Extension examples and stress tests

The examples describe future implementations and corpus/prototype checks;
no new fixtures or production code are part of this design asset.

### Current TLorentzVector and TVector3

TLorentzVector 4 has its current source members, including TVector3 and energy.
TVector3 3 has its own base/member schema. Known current encoding knowledge can
delegate these versions to metadata-generated plans; the fact that ROOT defines
a handwritten Streamer method does not force a handwritten current body plan.
The nested vector/base selector is resolved from its actual encoding context,
never by substituting outer version 4. A user view can expose ergonomic energy
and momentum accessors without renaming the file's members.

The first writer chooses the admitted current target and validates its nested
write dependencies. A future historical reader can register the real old body
layout without changing the core engine. If that old source has different
logical members, adapting them to a current-style view is explicit. Authentic
old fixtures remain a future compatibility expansion, not an implication of
the current codec contract.

### Automatically streamed user class

An unfamiliar conventional class with an explicit base, integer member, and
nested vector compiles from supported StreamerInfo into existing Record and
Primitive shapes. Dynamic inspection works without a Rust struct. An optional
typed mapping binds actual schema members; it does not implement a streamer.
Adding a conventional field in a new version changes the resolved source schema
and mapping requirements, not the core structural vocabulary. Strict metadata
mode requires explicit approval for the unfamiliar class.

### Custom class with two versions

For illustration, CustomRecord declares `id: i32` and `energy: f64`, with a
custom class buffer using standard version/count helpers. Version 1 writes id
then energy; version 2 writes energy then id. Their logical field names/types
can be the same despite the different custom byte order. This is a hypothetical
producer contract for the already agreed two-version custom fixture family,
not a claim about a built-in ROOT class.

An external package registers a custom-only decoder family for versions 1 and 2.
Preparation selects the admitted version body sequence, and execution appends
to the same shared id and energy columns using checked helpers. Version 3 is an
unsupported-family error rather than a metadata fallback. A separate encoder
may support only target version 2 and declare its class metadata. The fixture's
C++ dictionary/custom Streamer must agree with that contract for ROOT readback.
No new common value shape or core engine edit is necessary.

A later version changing actual fields uses a new source schema and an explicit
application mapping if desired. A schema checksum alone cannot detect changed
custom logic that a producer failed to version correctly; the registration's
producer/representation assumptions remain part of its contract.

### TClonesArray transport

The collection interpretation preserves properties and slot payload using the
agreed common shapes. Objectwise transport delegates occupied slots through
the admitted element representation and preserves encoded holes. Memberwise
transport selects the element schema/action layout once and uses memberwise
input, rather than looping the objectwise decoder. Split transport binds actual
count/member branches and source element identities.

Each is declared and verified independently. Dense read coverage and objectwise
sparse/write coverage follow the compatibility contract. A custom element with
only objectwise capability does not automatically work in memberwise or split
collections. Adding such support supplies the required physical plan without
adding a new logical collection category or changing the core engine.

## Established constraints

Class version, schema checksum, resolved schema identity, and physical transport
are distinct. Not every object contains a checksum or a standard version/count
envelope. Memberwise and split data can select schemas once through enclosing
metadata instead of framing every object. Same-name/same-version schemas can
differ, and legacy checksum algorithms can also differ for compatible schemas.

StreamerInfo describes members and bases; it does not encode arbitrary C++
streamer logic or universally prove that metadata-driven encoding was used.
Current TLorentzVector 4 and TVector3 3 illustrate that a handwritten Streamer
method can nevertheless delegate a particular version to automatic class-buffer
serialization. Historic versions are evidence for extension design, not added
milestone-one compatibility.

Typed Rust mappings remain separate from physical codecs. Both automatic and
registered interpretation must populate the already agreed shared schema and
buffer-backed values rather than creating new core shapes for every class.

## Completion and follow-on boundaries

The streamer extension contract is resolved. The exact carrier/helper types and registration
syntax will be tested by the ergonomic prototype. Writer finalization,
allocation/memory accounting, caching, dispatch granularity, parallel scheduling,
metadata access ergonomics, and further compatibility families remain the
existing follow-on decisions. This document sets their required extension
behavior without implementing them.

## Related decisions and evidence

- [Shared type model](type-model.md).
- [Projected batch access](projected-batch-access.md).
- [Milestone-one compatibility](milestone-one-compatibility.md).
- [Version/checksum/transport facts](../research/streamer-dispatch-facts.md).
- [TTree wire constraints](../research/ttree-wire-constraints.md).
- [TClonesArray transport facts](../research/tclonesarray-type-model.md).
- Writer lifecycle: [Define incremental new-file writing and finalization semantics](https://github.com/denehoffman/froot/issues/9).
- Memory and scheduling: [Choose the bounded-memory TTree reading and writing pipeline](https://github.com/denehoffman/froot/issues/12).
- Ergonomic validation: [Validate batch and streamer ergonomics with a throwaway prototype](https://github.com/denehoffman/froot/issues/13).
