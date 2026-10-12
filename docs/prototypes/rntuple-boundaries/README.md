# THROWAWAY RNTuple boundary prototype

Question: do pinned producer examples and small adapters support the shared
logical shapes while keeping native field/column identity, coordinate domains,
streamed-body intervals, and owner-linked attribute ranges explicit?
This is primary-source design evidence, not froot's implementation or a frozen API.

## Run

From the repository root:

```sh
rtk proxy direnv exec . bash docs/prototypes/rntuple-boundaries/run.sh
```

Uses the existing Rust toolchain and **ROOT 6.40.04**. No dependencies are added.
The runner creates a private `/tmp/froot-rntuple-boundary-PROTOTYPE.*` directory,
generates/finalizes/reopens three ordinary ROOT files, exports descriptors and
ROOT-unpacked columns, compiles Rust with rustc, and runs its adapters. Scratch
is removed on exit unless `FROOT_PROTOTYPE_KEEP=1`. Expected pinned ROOT warnings
describe experimental attributes and intentionally empty query ranges.

Open [logic.html](logic.html) directly for the independent free-play diagram and
tabbed walkthroughs. Its state is illustrative and does not execute Rust or ROOT.
Browser policy blocks local file rendering in this agent environment; script
syntax and pure model execution were verified separately, not visual interaction.

## Evidence path

| Source | Actual work |
| --- | --- |
| native_probe.C | ROOT generates nested vectors, optional, variant, and a later-added variant; 12 events over three clusters. Exports actual field/column/page/range descriptors and RColumn-unpacked indexes, switches, scalar values. Separate high-level readback provides expected events. |
| stream_probe.C | Explicit RStreamerField produces TLorentzVector v4, TVector3 v3, dense/sparse objectwise TClonesArray v4. Exports exact stored byte-column intervals after ROOT unpacking, actual page fragments, class metadata, and serialized extra StreamerInfo TList. Fresh C++ body readers and ordinary RNTupleReader independently verify them. |
| attribute_probe.C | TFile-backed owner with calibration and monitor sets, native schema 1.0, eight original rows and 38 actual ROOT query results. Exports persisted identity/order independently of sorted convenience iteration. |
| native.rs | Interprets exported indexes/switches/scalars into shared Record/Sequence/Optional/Variant columns. Normalizes cluster-local child coordinates, validates independent oracles, and slices public batches across physical boundaries. |
| stream.rs | Rust trait-dispatched bounded class-body codecs decode these exact current-class intervals into common primitive/record/byte/sequence/optional columns, retaining objectwise clone holes and companion properties. |
| attributes.rs | Owner-scoped decoded-row adapter preserves original identity/ranges/order and matches ROOT query membership. Explicit range writer admission accepts retrospective/empty-at-EOF ranges and rejects overflow/out-of-owner ranges before mutation. No attribute wire encoder runs. |
| shared.rs | Small recursive column carriers, validation, concatenation, and compact slicing. Coordinate wrappers distinguish source fields, physical columns, logical nodes, events, children, and byte offsets. |

Native compression is zero; Index64/Int32/Real64/Switch are the observed
representations. The ROOT export is already unpacked. Deferred earlier Switch
values genuinely have tag zero and no active alternative; their synthesized
zero page has no disk location. Rust retains Valueless rather than a fabricated
default. In this libstdc++ profile ROOT's C++ convenience variant reports index
255 but valueless_by_exception false; the source tag drives interpretation.

The streamed profile has four source fields, eight physical columns, sixteen
intervals, two clusters, and 1,920 bytes. Every clone interval crosses two actual
byte pages. Streamed value boundaries come from indexes, not pages. TLorentzVector
and TVector3 are direct class bodies, not an invented outer WriteObjectAny frame.
The extra-type-info TList is 970 bytes and records encountered TLorentzVector and
nested TVector3, while TClonesArray identity/version remains in its field metadata.

The Rust body codecs admit this fixed unreferenced TObject/current-version
profile only. Clone parsing admits objectwise TLorentzVector elements, fixture
extents up to 64 with present slots, and complete bounded bodies. Name bytes,
lower bound, base fields, serialized extent, and holes remain explicit. Logical
node IDs for codec-declared member schemas occupy a separate demonstration
namespace; they are not RNTuple field or physical column IDs. Class-specific
readers compose the shared shapes rather than extending the core with class enums.

## Proof boundary

ROOT performs container/envelope parsing, page loading/unpacking, checksum
verification, deferred-page synthesis, and extra TList metadata decoding. Rust
does not independently read the ROOT containers. Attribute data crosses an
already decoded export boundary; its explicit writer admission is a model.
The independent HTML demonstrates the rules with known observed examples.

There is no Rust RNTuple writer/footer/anchor engine, hard memory accounting,
allocation audit, performance calibration, real projected file-I/O pruning,
general metadata interpreter, compression/split transforms, historical/custom
v1/v2 streamer implementation, reference maps/cycles, all-empty or trailing-hole
clone profile, or full compatibility corpus. Fixed arrays/other primitive widths,
stored aliases, representation suppression/switching, corruption checks, and
publication/durability remain outside this narrow experiment. No selected-block
optimization or metadata/payload disk spilling is introduced. Scratch exports
are oracle interchange evidence, not a proposed production storage mechanism.

Prototype code and observed exports belong on a separate capture branch;
development retains the reviewed verdict and cited fact notes. No production
source, Cargo dependencies, or test suites are changed.
