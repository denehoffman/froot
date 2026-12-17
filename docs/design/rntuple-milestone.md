# First RNTuple milestone

Decision ticket: [Define the RNTuple milestone and format-specific design boundaries](https://github.com/denehoffman/froot/issues/14).

The user confirmed the shared understanding and approved updating, committing,
and pushing these documents on 2026-10-12. The canonical decision is the
[resolution comment](https://github.com/denehoffman/froot/issues/14#issuecomment-6128772643).
This document sets a milestone boundary and sequencing constraints, not an
implementation task list. No production code, fixtures, benchmark, or prototype
is implemented here.

## Confirmed direction

- Use pinned ROOT 6.40.04 as the first producer/readback oracle, recording actual
  format/version inventories rather than treating current branch documentation
  as proof of the pinned producer's capabilities. Support finalized RNTuples
  embedded in ordinary ROOT files, including multiple datasets and named objects.
  Bare containers and epoch-0 prototype formats are deferred.
- Reuse logical schemas, projections, immutable batches, typed/dynamic views,
  writer-input mappings, memory-accounting rules, and local byte sources. RNTuple
  has its own field/column mapping, page decoding, cluster coordinates, discovery,
  and finalization engine. Preserve inspectable physical/source identity without
  forcing TTree basket concepts into the shared interface.
- Initially write fixed-schema datasets incrementally into new files. Preserve
  the agreed ownership, failure, explicit finish, publication, and durability
  contracts, with RNTuple-specific metadata/footer/anchor completion. Schema
  changes during writing, unfinished-file recovery, and existing-file modification
  remain deferred.
- Fetch/decode necessary pages and structural columns, assembling contiguous
  public event batches independently of page/cluster boundaries. Do not require
  entire clusters resident. Shared budgets cover metadata, compressed/unpacked
  pages, caches, retained batches, and output together, with the agreed retry rules.
- Follow format compatibility rules for unsupported content. Unknown critical
  structural features prevent reading the affected dataset. Unsupported fields
  block their enclosing top-level field and dependent projections; independent
  supported top-level fields remain usable when permitted by the format. Preserve
  discoverable descriptors and explicit limitations; do not fabricate defaults.
- Native coverage includes full-width primitives, byte-preserving strings, fixed
  arrays, nested variable-length collections, native-metadata records, optionals,
  and variants, mapped to shared shapes while retaining source identity and
  field/type versions and physical representation metadata.
- Require ROOT-streamed TLorentzVector 4/TVector3 3, the two-version custom test
  class, and objectwise TClonesArray 4 including sparse slots. Retrieve serialized
  field intervals through the RNTuple engine, then use admitted registered Rust
  streamers. Native member projection and streamed parsing are distinct. Do not
  silently force native serialization over custom streamer semantics.
- Initially cover ordinary lossless physical representations, including bit
  booleans, default split scalar columns, and supported index encodings. Read raw,
  zlib, LZ4, ZSTD, and LZMA; write raw/zlib. Reduced-precision and quantized floating
  representations are deferred rather than silently changing precision.
- Read admitted stored aliases, per-cluster representation switches/suppression,
  footer schema additions, and ordinary pinned-producer deferred columns. Apply
  format-prescribed zero-filled values rather than Rust/C++ constructor defaults.
  Initial writing uses a fixed schema and one lossless representation per field.
- The shared Variant shape has an explicit valueless state where the source
  permits it. RNTuple tag zero can denote it, including deferred data. It is not
  absent Optional, unsupported content, a malformed tag, or an invented case.
- Linked attributes are required for reading/writing schema 1.0: multiple named
  sets, native user-field schemas, empty/overlapping ranges, and preserved entry
  identity/order. Owner-integrated access preserves the restrictions against
  nested sets, stored projections/aliases, and ROOT-streamed attribute fields.
- Verify anchor/envelope checksums, header associations, and page checksums when
  present before publishing affected values. Read checksummed and unchecked pages;
  initial writers enable page checksums. Valid identical/deduplicated locators
  do not imply uniquely owned byte ranges.
- Attribute writing accepts explicit checked half-open ranges on the owning
  RNTuple writer, within its already accepted entries. Allow overlaps and empty
  ranges, including empty at EOF. Preserve insertion order and complete attribute
  datasets before the main footer/anchor. Do not require ROOT's begin/commit API.
- Extend the acceptance plan with RNTuple native/streamed classes, physical
  boundaries/representations, aliases/deferred/valueless states, attributes,
  checksums, and mixed-container coverage. Require ROOT readback, logical access
  agreement, negative/resource checks, and controlled performance calibration;
  uproot comparisons require verified capabilities.
- A separate focused RNTuple prototype will test nested coordinates, valueless
  variants, streamed framing, and attribute ownership/ranges against pinned-
  producer examples before module-boundary selection. TTree stays the first
  implementation milestone; full RNTuple implementation follows separately.

## Baseline and containers

ROOT 6.40.04 is the first producer/readback oracle. Its anchor writer constants
are 1.0.2.0; even its pinned specification document describes 1.0.2.1 and feature
bit zero that its implementation rejects. Advertise compatibility from actual
producer/feature/representation fixtures, not a broad ROOT-release label or the
documentation title. Record epoch, versions, header/footer flags, field/type
versions, class metadata, and actual physical encodings in fixture manifests.

The first verified profile uses epoch 1 and zero header/footer feature flags.
Reject unsupported epochs and critical feature bits; smaller projections cannot
rescue a dataset whose mandatory structure is unknown. Higher version numbers
alone neither prove incompatibility nor grant a new compatibility claim. Known
framing can skip permitted extensions while validating their enclosing integrity;
do not ignore unrecognized critical fields/features based on a version number.

Support finalized ordinary ROOT containers. Discover RNTuple anchor keys through
the shared directory interface, alongside TTrees, named objects, nested
directories, and multiple datasets. Reuse deterministic latest/exact key-cycle
selection; do not infer exact-cycle semantics from ROOT's convenience name opener.
Pages/envelopes and hidden attribute anchors are reached by locators/footer links,
not by treating every payload as an enumerated directory object. Bare containers,
epoch-0 prototypes, remote protocols, and old-release inventories remain later
compatibility expansions.

## Shared logical model and separate engine

Both formats produce the same recursively composed, buffer-backed logical
schemas/batches. Select actual source fields through the shared selector/mapping
interfaces. Batch-local rows, global entries, cluster-local entries, child-element
indexes, and byte positions remain distinct checked coordinates. Preserve axes,
offsets, ordering, optional presence, active variant cases, and permitted valueless
state instead of flattening children or inventing objects.

RNTuple fields and physical columns are not interchangeable identifiers. Native
records have child fields but no principal payload column; collections require
their index/child dependencies. Source type names/aliases, field/type versions,
checksums where present, repetitions, physical widths, and representation choices
remain inspectable. Typed Rust requests are separate from native column mappings.
Do not import ROOT's permissive requested-type narrowing as implicit conversion.

Implement field/column mapping, anchor/envelope parsing, page locators, packing,
cluster coordinate resets, representation selection, and footer/anchor completion
inside an RNTuple engine. Share positional storage, compatible compression
mechanisms, budget ownership, schema/batch construction, mapping traits, codec
registry/context helpers where applicable, and writer lifecycle coordination.
Classic object streamers do not unpack native RNTuple columns. TTree basket
policies do not prescribe RNTuple pages or clusters.

Before stabilizing TTree interfaces, keep this source/physical distinction,
capability reporting, coordinate domains, and valueless Variant semantics
expressible. This requires format-neutral contracts, not a production RNTuple
engine during the map. Source names are literal: navigate actual parent/member
relationships rather than deriving them from punctuation or C++ display names.

## Native values and physical representations

Required native families are bool, signed/unsigned 8/16/32/64-bit integers,
full-precision f32/f64, std::string bytes, fixed arrays, nested variable collections,
records, optionals, and variants. Cover representative producer mappings using
std::array/C arrays, std::vector, native dictionary-defined or untyped records,
std::optional, and std::variant. Generic interpretation composes supported native
roles/encodings; a fixture inventory is not a new per-class core value enum.
Additional source container identities do not automatically grant every writer
target or C++ semantic conversion.

Native string values preserve explicit-length bytes, including zero and non-UTF-8
where the actual producer preserves them. Text conversion is explicit. RNTuple
metadata/schema names instead obey their UTF-8/naming rules; do not apply those
rules to all classic ROOT names or string values. Validate output names according
to their owner/format before mutation.

Read full-width unsplit and split scalar forms, bit booleans, and admitted
Index32/64 and SplitIndex32/64 forms for collections, strings, nullable and streamed
fields. Signed split integers require zigzag/byte splitting, split indexes require
page-local delta reconstruction, and full-width real splitting preserves bits.
Packing and ROOT compression are separate stages. Page transforms restart where
the encoding says, not at public batch boundaries.

Support changing active admitted representations between clusters and suppressed
inactive representations without treating absent pages as absent values. Stored
alias/projected fields resolve their actual physical references and source
identity; they differ from caller-selected projection. Validate counts, ownership,
dependency relationships, and format restrictions rather than duplicating a page
for every alias. Initial writing uses one admitted lossless representation per
field and exposes the target selection. Ordinary defaults must include full-width
scalar choices and full-width indexes, not silently narrower coordinates.

Read raw/zlib/LZ4/ZSTD/LZMA payloads, with exact codec framing/size/integrity checks.
Write raw/zlib. Legacy compression modes, Real16, truncated/quantized floats,
Double32_t-style precision reduction, and unverified mapping versions are deferred
unless separately admitted. Unsupported reduced representations are reported as
capability limitations rather than decoded through a guessed full-width layout.

## Deferred fields, variants, and schema evolution

Read supported footer schema additions and ordinary deferred columns from the
pinned producer. Their first-element indexes and omitted earlier storage prescribe
zero-initialized encoded values, including empty collections and valueless variant
tags. Synthesized pages have no on-disk locator. Do not perform I/O for invented
locations or replace their specified semantics with a C++ constructor or Rust
Default. Deferred-and-suppressed behavior follows the selected representation.

Nested deferred feature-bit cases not readable by the pinned oracle are deferred.
Initial froot writing has a fixed schema with no during-write extensions, stored
alias creation, or multiple alternative representations. Read coverage can exceed
output-target coverage.

Variant tag zero has explicit valueless semantics where allowed; other tags must
select an admitted alternative with valid child indexes. A valueless value is
neither missing Optional nor unsupported data. Typed mappings must represent it
or explicitly reject the conversion/binding. This clarifies the existing shared
Variant shape without adding another class-specific category.

Native C++ on-read class evolution, constructor defaults, and I/O-rule callbacks
are separate from stored deferred values. Froot executes no C++ callbacks and
does not silently rename fields, supply application defaults, or narrow numbers.
Application evolution stays an explicit mapping with retained source provenance.

## Streamed-object fields

Require producer-backed ROOT-streamed TLorentzVector 4/TVector3 3, custom test
versions 1/2, and TClonesArray 4 objectwise dense/sparse cases. Verify the actual
field transport and collection layout. Native class construction of TLorentzVector
and TVector3 fails in the project-shell 6.40.04 probe; their ordinary native
mapping cannot be inferred from generic record support. Explicit RStreamerField
or a declared producer streamer-mode choice supplies the relevant route.

A streamed field has index and byte columns. Retrieve its bounded value interval
and provide the class identity/version/checksum evidence plus encountered nested
StreamerInfo to registered/metadata-derived Rust interpretation. Each ordinary
producer value uses a fresh serialized buffer context. The body is streamed
directly by the known class: do not invent an outer WriteObjectAny pointer/class
header or require every custom class to start with one generic envelope.

Nested classes and references follow their admitted body protocol. Reuse the
existing checked helpers and explicit custom-family/version policy; metadata
still cannot infer arbitrary C++ byte logic. Preserve selected references and
collection properties under existing scope. Persistent TRef and cyclic graphs
remain deferred. Native class projection can prune columns; member projection
inside a streamed body may require its whole serialization interval and parsing
discarded members, which the plan explains.

Read capability does not grant write support for another version/transport.
Targets choose native or streamed encoding explicitly, declare their metadata,
and validate needed inputs. No silent force-native override bypasses custom
semantics. Producer-supported combinations of nested/native/streamed children
need their own evidence; accepting each family separately does not establish
every possible transport combination.

## Owner-integrated linked attributes

Include attribute schema 1.0 read/write on the owning RNTuple's ordinary interface.
Enumerate distinct named sets and their schemas before loading all values. Each
set is its own linked RNTuple with _rangeStart, _rangeLen, and native user fields
under _userData. Attribute-schema version is separate from file/field/class
versions. Unknown major versions fail explicitly; the initial supported wrapper
is 1.0, not an unrestricted promise about future minor-schema additions.

Names are distinct/nonempty and obey format rules; __ prefixes are reserved.
User fields use admitted native shapes. Nested attribute sets, stored projections/
aliases, and ROOT-streamed fields are rejected. TNamed/TObjString/TParameter
UserInfo objects are therefore not automatically native attribute values: their
TString members fail ordinary native construction. Any conversion to native
fields is explicit and preserves its chosen semantics, not an automatic universal
metadata map.

Preserve original attribute-entry identity/order and original half-open ranges.
All-entry access retains empty ranges; covering/containment queries have explicit
semantics and do not reinterpret zero length as all events. Overlaps coexist;
no last-wins coalescing, clipping, or renumbering hides entries. Check start+length
overflow and owner-domain validity independently from an optional queried subset.

Writing accepts explicit ranges wholly within already accepted main entries.
Allow an empty range at the current EOF; reject a start beyond it, an end beyond
it, or overflow before accepting the attribute row. Later event appends do not
extend earlier ranges. Preserve per-set insertion order; its schema stays fixed.
Attachment/mutation belongs to the Open writer and is accounted like other
metadata. Commit attribute datasets/anchors and register links before the main
footer/anchor. Do not silently drop pending/failed attribute work during finish.

ROOT's public producer captures current positions with BeginRange/CommitRange,
which can produce overlaps/empty ranges but offers no arbitrary retrospective
start/end argument. This constrains fixture recipes, not froot's explicit stored-
range interface. Attribute corpus generation uses TFile-backed RNTupleWriter::Append
and finishes the containing file; simple standalone writers cannot clone hidden
attribute datasets. Hidden anchors are not ordinary directory enumeration results.

## Memory, integrity, and completion

Schedule necessary pages and dependency columns, avoiding mandatory whole-cluster
materialization. Decode complete admitted pages initially, honoring packing and
checksum boundaries, and build compact immutable output. Account metadata/page
lists, compressed inputs, unpacked pages, offsets, codec state, caches, queues,
and retained output together. One large event or required unit that cannot fit
fails explicitly. Optional caches/speculation yield to necessary work; retained-
batch pressure is recoverable through the established explicit read path.

Reuse the no-spill budget contract; disk-spilling optimization is outside this
initial design. Payload flush does not reclaim all growing page-list/footer and
attribute metadata. Admission must reserve known finish workspace, and finite RAM
limits metadata inventories. Specific page/cache scheduling and reservation
implementation need evidence rather than copied ROOT defaults or TTree basket
counts. Synchronous ordered execution is the default; optional bounded parallelism
requires reservations and appropriate thread bounds.

Verify anchor and header/footer/page-list envelope checksums and header associations.
Checksum coverage includes permitted skipped extension bytes. Verify a fetched
sealed page's optional checksum before publishing its interpreted values. Read
pages with or without checksums; initial output enables them. These checks cover
required fetched data, not an implicit full-file scan of unselected pages.
Validate locator ranges and sizes; identical locators can denote valid deduplication
while arbitrary overlaps are not accepted. Shared storage is charged by allocation
ownership, not blindly once per locator or once per logical alias.

Incremental append consumes input synchronously under fixed target schemas.
Preflight errors remain recoverable before mutation; later failures make Failed
state. Payload/column/cluster flush keeps the writer open and is not a finalized
readback checkpoint. Finish completes pages/cluster groups, linked attributes,
required class/type metadata, main footer/anchor, and ordinary container bookkeeping
before requested sync and path publication. Supplied destinations, consuming
finish/abort, completion progress, late sync errors, and cleanup preserve the
existing writer contract. No unfinished-file recovery or in-place modification
is promised.

## Acceptance and sequencing

Apply the [release contract](acceptance-gates.md#release-contract) to RNTuple
as well as TTree. Controlled performance calibration remains part of the full
milestone and is deferred for 0.1.0.
Commit small diagnostic fixtures with pinned generator/dictionary sources,
observed schemas/representations/versions, expected values, and hashes; generate
large workloads on demand. Routine Rust checks remain ROOT-free. ROOT producer
and finalized froot-output readback are mandatory; uproot is additional only
where actual version/operation/representation capability has been verified.

| Corpus family | Required evidence |
| --- | --- |
| Native values | Every primitive width/signedness, ordinary float bits/special values, byte strings, fixed/nested collections, native records, optionals, variants and valueless states |
| Physical mapping | Compressed/uncompressed defaults, split/unsplit scalar/index forms, widths, page-local transforms, changing active/suppressed representations, and stored aliases |
| Deferred/schema additions | Footer additions, first-element boundaries, prescribed earlier zero/empty/valueless values, and rejected unsupported nested-feature flags |
| Streamed classes | Actual TLorentzVector/TVector3, custom versions, dense/sparse objectwise clones arrays, encountered nested StreamerInfo, and projection costs |
| Coordinates/batches | Unequal page boundaries, multiple clusters/groups, nested child counts/reset offsets, empty datasets, final partial units, varied batch partitions and retained outputs |
| Attributes | Multiple named native-schema sets, original entry identity/order, overlap/interleaving, empty ranges, all/covering/containment queries, and final linked-dataset completion |
| Container/integrity | Mixed TTree/RNTuple/named-object files, directories/cycles, anchor/envelope/header association, page checksums on/off, and valid deduplicated locators |
| Negative/resource | Traceable truncation/checksum/locator/count/tag/alias/version/feature mutations, supported independent projections, budget pressure/retry, oversized units, metadata/finish limits, and writer failures |

Require typed/dynamic/projection/batch-partition agreement and semantic output
fidelity. Byte-identical storage is not required. A valueless variant/deferred
zero or valid shared locator is a positive case, not automatically malformed.
Include RDataFrame production/consumption where its actual RNTuple path supports
the profile. Benchmark full/projected reads, incremental writes, nested native
workloads, streamed physics objects, and attributes using equivalent consumed
work and completion guarantees. Freeze profile limits/reference only after the
accepted controlled calibration and review process.

The focused [Validate RNTuple schema and storage boundaries with a throwaway prototype](https://github.com/denehoffman/froot/issues/17)
ticket depends on this decision and the completed ergonomic
prototype. It tests nested coordinate mapping, valueless state, bounded streamed
body framing/context, and owner/range attributes using pinned-producer examples.
Its evidence precedes the module-boundary decision; it does not build a complete
RNTuple reader/writer or prove calibrated performance. Revise the design when
evidence contradicts it rather than guessing producer behavior.

The [boundary feasibility review](rntuple-boundary-feasibility.md) records the
current representative producer/adapter evidence and human-review status.
Native arrays and attributes cross a ROOT-decoded export boundary; actual stored
streamed-body bytes are interpreted by narrow Rust codecs. Those distinct proof
boundaries accompany the shared-model findings.

TTree remains the first implementation milestone. The pipeline feasibility probe
and RNTuple boundary probe inform coherent module/public-contract choices before
the map becomes an implementation-ready specification. Full RNTuple read/write
and linked-attribute acceptance are the subsequent major milestone, rather than
a read-only success being treated as completion. Additional containers, reduced
precision, richer source mappings, remote I/O, schema-changing writes, reference
graphs, and historical versions remain later expansion with explicit evidence.

## Related decisions

- [Shared type model](type-model.md).
- [Projected batch access](projected-batch-access.md).
- [Streamer contracts](streamer-codecs.md).
- [Writer lifecycle](new-file-writing.md).
- [Metadata access](metadata-access.md).
- [Memory pipeline](ttree-pipeline.md).
- [Acceptance gates](acceptance-gates.md).
- [RNTuple format constraints](../research/rntuple-design-constraints.md).
- [Pinned producer and field-mapping facts](../research/rntuple-milestone-facts.md).
