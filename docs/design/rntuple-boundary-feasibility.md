# RNTuple schema and storage boundaries — prototype review

Decision ticket: [Validate RNTuple schema and storage boundaries with a throwaway prototype](https://github.com/denehoffman/froot/issues/17).

The user confirmed the findings and approved capture, commits, and one push of
both branches on 2026-10-12. The canonical decision is the
[resolution comment](https://github.com/denehoffman/froot/issues/17#issuecomment-6133903629).
The [primary-source prototype capture](https://github.com/denehoffman/froot/tree/53a754bcc4715e354d56a64af928737842484692/docs/prototypes/rntuple-boundaries)
lives on `codex/prototype-rntuple-boundaries`.
Ignored local assets live in `docs/prototypes/rntuple-boundaries/`: ROOT generators
and independent consumers, exported descriptors/arrays and actual body bytes,
Rust adapters, a one-command runner, observed output, and an independent HTML
walkthrough. Development keeps this verdict and three cited fact notes.
The narrow prototype ignore exception belongs only on the capture branch;
ordinary git add was used without forcing ignored files. No production source, Cargo dependencies, or test
suites are changed.

## Verdict

Keep the agreed [RNTuple milestone boundaries](rntuple-milestone.md).
The representative native and streamed values compose the existing shared
Primitive/Bytes/Record/Sequence/Optional/Variant shapes. No new class-specific
structural category is needed for these examples. Source schemas, logical nodes,
physical columns, and coordinate domains remain separate. Native interpretation
and streamed class-body interpretation share their output structures while
requiring different transport adapters.

Preserve explicit Valueless and source attribute-entry identity/order. Actual
producer evidence confirms these distinctions; C++ convenience behavior must
not supply defaults or silently replace source identity/order. The narrow
adapters do not freeze their demonstration Rust names or signatures.

## Actual producer and adapter evidence

The final combined generator/oracle/adapter run used Rust **1.98.1** and project
ROOT **6.40.04** on **2026-10-12**. All three C++ producers finalize and reopen
ordinary ROOT containers. Rust consumes exported descriptors and already
ROOT-unpacked native/index/byte columns, not the ROOT containers themselves.
ROOT generates/checks the data; separate high-level consumers provide oracles.

| Boundary | Observation |
| --- | --- |
| Native nested collections | 12 events, three clusters `0..4`, `4..7`, `7..12`, 18 double values, empty outer and inner collections. Rust normalizes both offset levels and verifies every value against independent event exports. |
| Physical identity | Native physical IDs happen to coincide with field IDs; streamed data has four source fields and eight physical columns. Typed carriers and actual owning-field relationships keep identities distinct. |
| Native projection dependencies | `nested` requires both collection index columns and its value column. The adapter can construct nested-only logical columns; actual projected file I/O is not implemented. |
| Coordinate domains | Cluster-local event, inner-collection element, alternative-child index, and byte positions reset on their own axes. Cluster iteration arrives out of entry order; assembly uses actual entry ranges. |
| Page versus batch | Unequal native page boundaries are exported. Rust slices event batches `0..2`, `2..9`, `9..12`, normalizing offsets and compacting variant alternatives independently of page/cluster boundaries. |
| Optional and Variant | Absent/present optional values and active variant tags/values match ROOT. A genuinely deferred variant has tag zero for four earlier events and no child values; Rust retains Valueless. |
| Typed conversion | An active-only Rust enum adapter rejects the deferred source state explicitly, while an admitted active value converts. No constructor/default case is invented. |
| Streamed values | Sixteen actual stored, unpacked class-body intervals over two clusters, 1,920 bytes. Rust fully consumes TLorentzVector v4, TVector3 v3, dense and sparse objectwise TClonesArray v4 bodies. |
| Value interval versus page | All clone intervals cross two physical byte pages. Sparse extent four retains occupied slots 0/3 and holes 1/2; companion name bytes, lower bound, and base fields stay explicit. |
| Per-value context | Every interval gets a fresh bounded Rust cursor and fresh C++ class-body reader; repeated bodies are byte-identical across values/clusters. No invented outer WriteObjectAny frame is added. |
| Streamer metadata | Actual extra information is a 970-byte serialized TList with TLorentzVector v4 and nested TVector3 v3. TClonesArray's own identity/version/checksum remains in its field descriptor even though this callback inventory omits its own StreamerInfo. |
| Attributes | Owner with 12 accepted events, two named native schema-1.0 sets, eight original rows, overlaps and empty ranges at zero/EOF. Hidden anchors are discovered through the owner, not ordinary directory keys. |
| Attribute queries | Rust matches all 38 ROOT query-result memberships. Complete enumeration includes empty rows; covering and both full-containment predicates omit them. Empty query ranges return none. |
| Explicit range admission | Retrospective `[1,4)` and empty EOF ranges are accepted in the writer-admission model. Overflow, start past accepted EOF, and end beyond accepted EOF reject before row-count mutation. This is not a Rust attribute wire-writing proof. |

The native profile uses actual unsplit `Index64`, `Int32`, `Real64`, and `Switch`
representations with compression zero. A synthesized deferred zero page has no
disk locator; it is not fabricated storage. Ordinary valid deduplication also
appears: active `choice` and `lateChoice` Switch pages share locators in later
clusters. Alias identity, logical column identity, and allocation ownership must
not be inferred from a claim that each locator is uniquely owned.

## Shared shapes and explicit provenance

Native descriptors contain actual field parents and literal names. The adapter
follows those relationships rather than deriving hierarchy from punctuation.
The producer uses valid ordinary names; this probe does not establish support
for punctuation forbidden by RNTuple's naming rules.

Nested indexes feed `Sequence(Sequence(Primitive))`; zero/one child counts feed
Optional validity and packed values; Switch tags/indexes feed Variant alternatives
and explicit Valueless. Structural validation, concatenation, and compact slicing
work recursively on those carriers. Class-specific byte readers use the same
carriers for base/member records and `Sequence(Optional(Record))` clone slots.
Adding these readers does not add per-class alternatives to the core shapes.

Logical node IDs for codec-declared member schemas are demonstration IDs in a
separate namespace, not RNTuple source IDs or physical column IDs. Actual field
class/version/checksum metadata is retained independently. The body codec is
chosen by admitted class/version; native column decoding is a different engine
responsibility. A request for a streamed member still needs the selected bounded
class body and its parse costs; native dependency selection alone cannot expose it.

For deferred `std::variant<int,double>`, this installed libstdc++ profile reports
C++ index 255, neither alternative active, and valueless_by_exception false.
The actual stored/synthesized Switch tag zero is authoritative for the shared
state; the convenience flag is not a substitute for source interpretation.

## Attribute identity and owner behavior

Calibration persisted IDs are `0,1,2,3,4,5`. ROOT's start-sorted catch-all iterator
returns `0,2,1,3,4,5`; coverage of event 3 returns `2,1,3`. The adapter preserves
the original stored order, yielding IDs `1,2,3` for that query with identical
membership. No ID is renumbered, no overlap is coalesced, and empty ranges remain
empty. Original row identity/order and filtered membership are separate concerns.

The user fields retain their ordinary native Record/Primitive/Bytes schema on
the owning set. Explicit writer range checks operate against already accepted
owner entries; later event appends would not extend earlier stored ranges.
ROOT's BeginRange/CommitRange convenience API constrains the producer recipe,
not the chosen froot explicit retrospective-range interface.

## Proof boundary and remaining work

ROOT performs container/envelope parsing, page retrieval/unpacking, checksum
verification, deferred-page synthesis, metadata registration/TList decoding,
and C++ readback. Native/attribute data crosses an exported decoded boundary.
The stream byte extraction reads actual stored byte-column intervals; it does
not reserialize recovered objects. Rust body decoding therefore supplies real
byte-level evidence for the admitted narrow bodies, while native engine and
attribute wire behavior remain outside its proof.

The body codecs admit only this current-version unreferenced TObject profile,
objectwise TLorentzVector clone elements, extents up to 64 with present slots,
and complete bounded bodies. Truncated TLorentzVector and overflowing exported
byte intervals reject. Historical/custom v1/v2 classes, reference graphs,
all-empty/trailing-hole clone profiles, general metadata-derived interpretation,
compression/split encodings, fixed arrays/other primitive widths, stored aliases,
representation switches/suppression, unknown-feature/corruption coverage, and
general schema evolution remain required corpus/implementation work, not proven
coverage here. Actual deferred source reading does not change the fixed-schema
initial froot writing decision.

There is no Rust RNTuple writer/footer/anchor engine, full projected file reader,
publication/durability, hard-memory instrumentation, allocator audit, or calibrated
performance. Rust adapters allocate ordinary small owned vectors/maps; ROOT's
oracle allocations are external. Whole exported data is deliberately loaded for
this probe, so its convenience does not establish a production scheduling policy.
Scratch ROOT files and exports are oracle evidence, not disk spilling or a proposed
production interchange mechanism.

The HTML is an independent state illustration with free-play and guided cases.
Its script syntax and pure walkthroughs were checked in Node. Browser policy
blocks local rendering; visual/browser-interaction verification is unavailable.
No test suite was introduced.

## Follow-on

Accept this representative boundary evidence and its limits, then resolve
[Choose crate module boundaries and public extension seams](https://github.com/denehoffman/froot/issues/15).
Combine it with the [TTree pipeline feasibility findings](ttree-pipeline-feasibility.md)
and [batch/streamer ergonomic findings](batch-streamer-ergonomics.md). Production
compatibility/resource/performance claims still require the full
[acceptance gates](acceptance-gates.md).

Evidence notes:

- [Native coordinates and valueless state](../research/rntuple-native-boundary-facts.md).
- [Streamed value intervals and class metadata](../research/rntuple-stream-boundary-facts.md).
- [Owner-linked attribute ranges and query behavior](../research/rntuple-attribute-boundary-facts.md).
