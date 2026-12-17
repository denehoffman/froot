# Crate modules and public extension interfaces

Decision ticket: [Choose crate module boundaries and public extension seams](https://github.com/denehoffman/froot/issues/15).

The user approved the documents and their commit/push on 2026-10-12.
Canonical decision: [architecture resolution](https://github.com/denehoffman/froot/issues/15#issuecomment-6134555431).
This document records architecture and
interface contracts; it adds no production implementation, Cargo dependencies,
test suite, or existing prototype code to the runtime crate.

## Confirmed direction

- Start with one froot crate and internal modules. A future proc-macro crate may
  generate ordinary implementations of the public mapping/codec interfaces;
  it is not required to use them manually.
- Prioritize working correctness and interoperability, with performance work
  allowed alongside them. Prepare bindings, preserve native column access, and
  design allocation/resource ownership from the start. Ergonomic polish follows;
  it must not supply unstated defaults or change source interpretation.
- Separate storage I/O, ROOT container handling, logical schemas/batches,
  class streamers, TTree/RNTuple engines, and shared execution machinery.
  A module owns meaningful implementation behind its interface rather than
  forwarding every operation through another public trait.
- Public extension seams cover byte sources, typed read mappings, writer-input
  mappings, and separate decoder/encoder factories and plans. Publish the
  checked descriptors, contexts, views, and builders those implementations need.
  Shared allocation internals remain private.
- Keep format planning, scheduling, caches, and finalization interfaces private
  initially. Expose format-specific inspection without granting mutation of
  engine state or requiring external code to implement an entire format engine.
- New class/version support normally changes a registered interpretation, its
  declared schema/capabilities, and corresponding evidence. It does not require
  a new class-specific alternative in the structural vocabulary.
- Schemas, batches, and checked byte primitives do not depend on TTree/RNTuple
  implementation types. Engines retain source/physical descriptor relationships
  and translate supported interpretations into the common model.
- Allocation accounting is separate from scheduling and format policy. Charges
  and reservations live with their owned/shared storage, including retained
  batches. Engines select necessary storage and flush/finish requirements;
  execution coordinates progress and publication.
- Schema, batch, and view types are concrete validated structures, with checked
  builders. Traits are used for actual variations in sources, mappings, and
  codecs, rather than making every core data structure externally implementable.
- Preparation resolves names, mappings, schemas, and codec selection where
  possible. Reusable plans retain frozen information; explicit contexts own
  mutable execution state. Dynamic dispatch is allowed where useful without
  imposing repeated field lookup or owned payload allocation in event loops.
  Unexpected runtime class/version cases still receive their required checks.
- The facade offers shared dataset preparation/batches alongside explicit TTree
  and RNTuple owner handles. UserInfo, attributes, directory objects, and key
  operations stay on their ordinary owning interfaces.
- Container/format modules load and validate source metadata; preparation gets
  an owned class/schema catalog with provenance and ambiguity preserved. A
  custom codec can use admitted declared class/version information without an
  assumption that its own StreamerInfo must be present.
- Parallel-capable sources and actual prepared plans use explicit capability
  routes. Thread-safe factories do not imply thread-safe returned plans.
  Sequential implementations remain eligible; unsupported execution settings
  fail before processing rather than adding mandatory thread bounds to every
  public extension trait.
- Verification crosses each owning module's interface. Routine checks are
  ROOT-free, with a small set of external-extension and cross-module workflow
  checks plus pinned ROOT interoperability tooling. Filesystem failure seams
  stay private; tests do not mirror private caches or execution steps.

## Module responsibilities

This table groups responsibilities; it does not freeze directory names, exact
Rust signatures, or a separate published crate for each row.

| Module | Interface responsibility | Implementation it owns |
| --- | --- | --- |
| Storage I/O | Exact positional byte reads and standard seekable destinations | Source adapters, checked ranges, local access and sink adaptation |
| Wire/compression helpers | Internal checked byte and supported codec operations | Primitive framing/byte order, exact decode sizes and declared codec workspace; reuse only where format contracts agree |
| ROOT container | File/directory/key discovery and named-object access | Container bookkeeping, cycles, metadata bootstrap and inventories |
| Schema | Source class identities and logical schema graph | Checked field/node handles, shapes, provenance and selection |
| Batch | Immutable typed/dynamic structural views and checked construction | Column ownership, offsets/validity/cases, retained descriptors and validation |
| Class streamers | Explicit registry, preparation, bounded execution and output declarations | Conventional metadata plans, standard class codecs, custom-family/version dispatch and serialization contexts |
| TTree engine | Prepared TTree reading/writing plus layout inspection | Branch dependencies, basket framing/indexes, entry transport and tree finalization |
| RNTuple engine | Prepared RNTuple reading/writing plus layout inspection | Field/column mapping, pages/packing, coordinates, deferred values, attributes and footer/anchor finalization |
| Resources | Limits, admission helpers and accounting snapshots | Allocation ownership, charges and reservations retained by storage |
| Execution | Progress, iteration and writer lifecycle coordination | Optional ordered jobs, cancellation, failure state and publication mechanics |
| Access facade | Ordinary owner-integrated read/write workflows and mapping integration | Typed dataset dispatch, binding integration, fallible iteration and configuration |

## Dependency direction

Arrows denote a module using another module's interface. This is an illustrative
dependency direction, not a promise to implement a trait for each arrow.

```mermaid
flowchart TD
    Facade[Owner interfaces and mappings] --> Engines[TTree / RNTuple engines]
    Facade --> Execution[Execution coordination]
    Facade --> Container[ROOT container]
    Engines --> Container
    Engines --> Streamers[Class streamers]
    Engines --> Model[Schemas / batches]
    Engines --> Execution
    Engines --> IO
    Engines --> Wire
    Container --> Streamers
    Container --> IO[Storage I/O]
    Container --> Model
    Streamers --> Model
    Streamers --> Wire[Checked byte primitives]
    Streamers --> Resources[Allocation accounting]
    Model --> Resources
    Execution --> IO
    Execution --> Resources
    Execution --> Model
```

Execution uses private contracts and injected format work; it does not import
the concrete engines that satisfy those contracts. A file-level coordinator
uses injected container emission as well, rather than making the lower container
import dataset engines. Format-specific finalization remains engine work; shared
failure/publication mechanics are coordination work.

Metadata bootstrap is container work using admitted standard metadata
interpretation before automatic class plans can rely on discovered schemas.
The resulting catalog is validated owned data passed into preparation; RNTuple
additionally contributes its actual encountered type metadata. Interpretation
does not call back into file traversal, and the logical model never imports a
container or physical format implementation. Declared field class identity and
encountered nested metadata remain separate when their inventories differ.
Unknown mandatory structure and unresolved ambiguity remain explicit errors.

## Accounting scope and retained ownership

The opened file reader owns one accounting controller for its metadata, plans,
dataset work, caches, loaded objects, and reader-produced batches. Dataset
handles and batch readers created from it use that same limit; they do not
create extra independent implicit budgets. Retaining batches from one tree can
reduce capacity available to another tree in the same file reader.

Independently opened file readers establish separate explicit budgets. The
file writer likewise has one controller across all datasets, named objects,
metadata, queued work, and finalization. There is no per-dataset limit that
silently multiplies the owner's configured capacity.

Owned/shared storage retains its accounting lifetime after the original reader
is dropped. Shared allocation capacity is charged once within its scope;
cloning views or moving a buffer into published output does not create a second
charge or remove the first. Old and replacement allocations coexist during
growth; reservations become allocations without double counting. A limit
reduction cannot revoke live ownership. Optional caches and unpublished work
can be released under pressure; caller-retained immutable values remain valid.

This clarifies the existing [pipeline policy](ttree-pipeline.md), rather than
introducing a process-RSS guarantee. Caller-owned writer input and destination
storage remain excluded. External adapter/runtime allocations and arbitrary
hidden custom-codec allocation are not made bounded by a trait definition;
cooperating codec retained/transient workspace uses the declared helper or
reservation contract. Configured limits remain distinct from event/byte/basket/
page targets; no spilling or silent limit increase is added.

## Public interfaces and private implementation

The ordinary owner interfaces provide a small workflow surface: open or create
a file, discover/select an owner, prepare its interpretation/target, read batches
or append compatible input, and explicitly finish/abort writing. Format-specific
inspection and owner metadata extend that workflow without exposing the executor.
The final method names are implementation work, not a second architecture decision.

| Public surface | Contract retained behind that interface |
| --- | --- |
| File/directory/key handles | Literal names and explicit navigation/cycles, source discovery, supported named-object loading, coordinated new-file creation |
| Common dataset handle and TTree/RNTuple owner handles | Shared preparation/batches; format-specific layouts and capabilities; UserInfo on TTree, attribute sets on RNTuple |
| Concrete schema/selectors/batches/value views | Provenance, scoped checked identity, selected-field availability, original coordinates and structural validation |
| ByteSource and supplied standard Write + Seek destinations | Exact stable positional reads and exclusive emission; local/memory source adapters; no new mandatory sink trait |
| Typed read/value mappings and writer-input mappings | Explicit logical selection/conversion and borrowed views; manual implementation possible; wire support remains a codec responsibility |
| Registry, separate decoder/encoder factories and plans | Frozen source/target selection, nested resolution, independent read/write/transport capabilities and declared output metadata |
| Checked requests, bounded inputs/contexts, builders and workspace helpers | The complete support surface external codecs/mappings require, without private buffer access or unrestricted file traversal |
| Options, capability/plan explanations, errors and accounting/progress snapshots | Known prerequisites and observed limitations, contextual causes, recoverable pressure, terminal writer failure and completion stages |

Schemas, batches and views are concrete types with validated construction.
Read-only public descriptors expose branch/field/column identity, representation,
class/version/checksum evidence and projection costs. Their owning engine holds
the mapping to private physical plans; the shared schema never imports a basket
or page implementation. The core vocabulary remains structural rather than a
per-class value enum. Unsupported values/fields are explicit capabilities or
errors, not Optional/Valueless tags or fabricated defaults.

Private implementation includes parsers and compression adapters, allocation
storage/ledger mechanics, format plan construction, cache layouts, worker queues,
destination emission coordination, and metadata/footer/header completion.
Internal engine contracts are justified by the two formats; internal filesystem
contracts support publication/sync control. Neither becomes a public extension
trait solely to let a test replace it.

Public extension dependencies must themselves be public. For example, a factory
cannot require an inaccessible source descriptor or builder, and a mapping
cannot need private column storage. Public checked helpers expose behavior
without making every allocator, column representation, or operation replaceable.
Destination implementations use the standard Rust traits already selected.

## Preparation, execution, and completion

Preparation freezes registry selection, validates schema/target/projection and
known capabilities, resolves reusable bindings and child plans, and retains
the metadata it needs. A temporary request/catalog wrapper cannot become a
dangling plan borrow. Mutable cursors, object/class maps, scratch and source
progress belong to explicit execution contexts with actual serialization scope.

Resolve names and source relationships once where possible. Typed batch binding
crosses the checked mapping interface once before ordinary row iteration;
primitive native slices and borrowed structural views then use direct access.
Format/class plans may use trait objects for preparation and execution without
allocating an owned Rust payload for each event. Bulk specialization is allowed
behind the same interface where the actual transport permits it. Unexpected
runtime class/version selectors and value-level conversions still need checks.

Default execution is synchronous and ordered. A parallel route requires actual
source sharing and prepared-plan bounds; factory Send/Sync alone is insufficient.
The thread-safe prepared-plan carrier or constructor must preserve those bounds
explicitly instead of casting a sequential erased plan or trusting a Boolean.
Non-Send sequential codecs remain eligible. Worker/context/output ownership,
reservations, queues and cancellation follow the existing pipeline contracts.

Container/format metadata loading supplies validated owned catalog data, with
source provenance, version/checksum availability and conflicting definitions
preserved. Bootstrap uses admitted standard metadata knowledge. A source class
descriptor is separate from the set of encountered StreamerInfo records: a
known custom family does not require its own record to appear in every callback
inventory. Neither absent information nor an unsupported future version selects
a guessed newest/nearest codec. Encoders declare their target and metadata;
container emission does not infer it from the requested Rust view.

Each engine owns its real physical interpretation and format completion: TTree
branches/baskets/indexes and RNTuple fields/columns/pages/attributes/footer/anchor.
Shared execution coordinates the file writer's exclusive destination, acceptance,
failure state, finish ordering, publication and synchronization. Format tasks
provide their completion and declaration requirements through private contracts.
Path publication waits for all required object/dataset/container completion;
payload flush remains distinct from finalization and durability.

The same schema and structural-buffer machinery supports retained standalone
objects and metadata without inventing event datasets. Object/value mapping
does not require an event-specific carrier. Loaded views perform no hidden I/O;
explicit load/prepare remains fallible. Original owner identity, order, aliases,
absent/empty distinctions and attribute ranges are not flattened into a universal
metadata entry layer.

## Locality when adding support

| Change | Owning implementation and verification |
| --- | --- |
| Conventional automatically streamed class | Source metadata interpretation and declared logical shapes; admitted-layout fixtures and typed/dynamic agreement |
| New custom class/version | Decoder/encoder factories, selectors, declarations and bounded body protocol; version/transport and independent ROOT evidence |
| Another collection transport | The engine/streamer transport adapter and capability declaration, using existing Sequence/Optional/Record structures |
| RNTuple native encoding | RNTuple unpacking, column dependencies and coordinate logic; physical-representation and integrity corpus |
| Different Rust analysis view | Public read/value or writer-input mapping and optional explicit conversion; no new wire decoder |
| Future proc macro | A later companion crate generating ordinary public mapping/codec implementations; it does not require private runtime internals |
| Future storage adapter | ByteSource or the separately designed async interface, with source semantics and operation evidence; body interpretation stays buffer-based |

Changing an encoding does not justify scattering class-name cases across the
file reader, batch representation, typed view, and writer. Metadata-derived
plans and registered plans share validated construction. Declared capabilities
remain separate from a class's representable shape; no table entry grants every
class/version/transport a read or write implementation.

## Verification and staged delivery

Verify observable contracts through each owning module's interface. Pure schema,
buffer, framing and planning behavior can have focused ROOT-free checks at those
interfaces. Byte-source/destination adapters exercise complete reads, errors and
partial writes. An external consumer checks that public mappings and factories
work without private state. Owner-level workflows check typed/dynamic/projection
agreement, retained lifetime/pressure/retry, metadata and writer completion.

Pinned ROOT producer/readback tooling supplies independent interoperability;
it remains outside runtime I/O. Private filesystem adapters control relevant
publication/sync failure cases. Tests survive changes to private cache layouts,
worker bookkeeping and parser decomposition. Use the already selected
[acceptance gates](acceptance-gates.md), not a second competing test policy.

Build TTree functionality first while keeping the RNTuple-required identities,
coordinate domains, valueless state and streamed/native distinction expressible.
The subsequent RNTuple implementation uses its own engine. First make the
behavior correct and interoperable; pursue performance alongside it with
measured evidence and accounted ownership; add macros/conveniences after the
manual interfaces work. A placeholder module or compiled feature is not a
compatibility claim. The [release contract](acceptance-gates.md#release-contract)
defers controlled performance calibration for 0.1.0.

## Remaining pre-implementation decision

[Define initial crate features, dependencies, toolchain, and platform support](https://github.com/denehoffman/froot/issues/18)
is the next design ticket after this architecture decision. It covers the
initial feature/dependency/support profile, minimum Rust verification and
platform guarantees. Defaults and configuration exposure must respect the
budget/capability contracts; unmeasured tuning and performance thresholds keep
their existing calibration process. Optional ergonomics and broader integrations
remain later work. No initial dependency versions, feature flags, MSRV or new
platform guarantees are silently selected in this document.

The short [architecture ADR](../adr/0001-shared-model-and-extension-seams.md)
records the trade-off: concrete validated structures and public source/mapping/
codec seams, with private format execution rather than an open backend framework.

## Evidence constraints

- [Cross-crate ergonomic evidence](batch-streamer-ergonomics.md) supports public
  mapping and separate codec factory/plan interfaces; temporary bindings do not
  own the borrowed row view's payload.
- [TTree feasibility evidence](ttree-pipeline-feasibility.md) supports shared
  charges, old-plus-new growth admission, explicit retained-batch retry and
  reserved finish workspace. Its fixed-schema replay is not a general serializer.
- [RNTuple boundary evidence](rntuple-boundary-feasibility.md) requires distinct
  source/physical identities and coordinate domains, explicit valueless state,
  whole streamed-value intervals independent of pages, and preserved owner ranges.
  Its ROOT-unpacked exports are not a production Rust page engine.

The architecture must retain those proof boundaries and the full acceptance
requirements; a demonstration implementation is not copied into production.
