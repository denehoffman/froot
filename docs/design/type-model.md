# Shared type model

Decision ticket: [Define the logical data model shared by TTree and RNTuple](https://github.com/denehoffman/froot/issues/5).

The user confirmed the shared understanding on 2026-10-11. The canonical
decision is the [resolution comment](https://github.com/denehoffman/froot/issues/5#issuecomment-6114541852).
This document is its local design asset, with examples and evidence pointers;
it is not an implementation plan.

## Confirmed principles

- Use a small recursive structural vocabulary shared by TTree and RNTuple.
  Adding a supported ROOT class usually composes existing shapes.
- Dynamically interpret unfamiliar classes when their metadata and encodings
  are supported. A Rust struct is optional; arbitrary custom serialization
  requires a registered codec.
- Separate logical shapes, source schemas, and physical encodings.
- Preserve source class identity, class version, available schema checksum,
  explicit base subobjects, and qualified member identities. A requested Rust
  type is a separate mapping.
- Represent schema definitions as a graph of identified nodes. Recursive
  schemas do not imply that cyclic object values are supported immediately.
- Preserve persisted per-instance collection properties through companion
  record fields. Source-encoding availability remains explicit.
- References retain the actual runtime class of their target. This is distinct
  from a variant with a declared set of alternatives.
- Event batches use recursively composed, buffer-backed arrays described by
  the shared schema: primitive buffers, record children, sequence offsets, and
  optional-value validity. Split and objectwise readers can populate the same
  structures. Typed access and dynamic inspection share them; owned event
  materialization is explicit.
- Preserve numeric widths and signedness. Typed mappings validate compatibility;
  conversions, lossy transformations, and missing-field defaults require explicit
  caller choices. Strings preserve bytes; text conversion is explicit.
- Discovery, reading, and writing are separate capabilities of a particular
  source interpretation. A known class shape does not imply support for every
  physical encoding or for writing that encoding.

## Structural vocabulary

```text
Primitive
Bytes
Record(fields)
FixedArray(length, element)
Sequence(element)
Optional(value)
Variant(alternatives)
Reference(target)
```

Shapes compose through schema-node references. These are schema concepts,
not Rust enum declarations or a promise to allocate a boxed value tree for
every event. A source type can have a supported logical shape while a particular
physical encoding remains unsupported.

The full vocabulary belongs in the design now. Individual producer features
and encodings enter the compatibility roadmap separately.

### Variant state

Variant values retain their declared alternative identities and can explicitly
have no active alternative when the source representation permits a valueless
state. Such a state is distinct from an absent Optional, unsupported content,
and an invalid or out-of-range case selector. Do not fabricate an active case.
Typed mappings must represent this state or explicitly reject it rather than
silently constructing a default Rust enum variant.

This clarification was accepted during [Define the RNTuple milestone and format-specific design boundaries](https://github.com/denehoffman/froot/issues/14#issuecomment-6128772643).
RNTuple's switch tag zero, including format-prescribed deferred zero data,
motivates it. This extends value-state semantics within the existing Variant
shape; it does not add a class-specific structural category.

## Composition examples

### TLorentzVector

Its record contains a nested TVector3 record and an energy value. TVector3
contains three floating-point coordinates. Base subobjects remain explicit
in the source schema; simplified typed views may expose a more convenient
Rust structure. Current compatibility targets are TLorentzVector class version
4 and TVector3 version 3.

A class version requiring a different streamer changes interpretation of the
source bytes, not the list of structural shape categories.

### TClonesArray

The slot payload can be described as:

```text
Sequence(Optional(Particle))
```

Here Particle is a record with its own class identity and base subobjects.
Persisted array properties such as its name and lower bound belong in companion
record fields; they are values rather than constant type annotations. A common
collection view can select the slot payload.

The user requires sparse positions to follow actual ROOT semantics. Objectwise
serialization explicitly stores presence bytes. The proposed sparse payload
`[particle A, empty, particle B]` therefore retains three indexed slots when the
source encoding preserves them. ROOT 6.40.04 producer/readback experiments
confirmed this for objectwise named objects and unsplit TBranchObject trees.
Explicitly declared trailing empty slots also survive that encoding. Preserve
the serialized extent rather than reconstructing it from occupied objects.
Sparse behavior in other encodings is not inferred from this shape. Allocation
capacity is distinct from serialized extent and is not preserved as event data.

Objectwise, memberwise, and split collection transport require different codecs
or interpretation plans, even when their values use the same structures.

### Nested collections

```text
Sequence(Sequence(Primitive))
```

No new structural category is needed. This establishes representability;
first-milestone decoding coverage remains narrower than the model.

## Applying the model

Discovery retains source descriptors even where logical interpretation or
materialization is unavailable. Unsupported content is a capability limitation,
not an Optional value or a fabricated default. A projected result contains only
successfully interpreted selected values; required structural dependencies can
still make a projection unsupported. Unknown critical structural features can
prevent discovery altogether.

Field identity follows the source schema, including base subobjects, rather
than assuming a split branch name is the complete member identity. Typed views
validate their requested fields and can explicitly rename, flatten, or convert
them. Logical fields and physical branches/columns remain separate concepts.

References preserve alias identity and actual target class within their decoded
object context. Native pointer addresses are not logical values. Persistent
TRef resolution and cyclic value graphs remain outside the initial compatibility
contract; the schema can describe references without promising those encodings.
Handle layout, ownership, and lifetimes belong to the projected-access design.

## Extension stress tests

| Change | What changes | Core shapes |
| --- | --- | --- |
| Add an automatically streamed user class | Source schema graph and a metadata-derived interpretation, provided its encoding and composed member shapes are supported | Unchanged |
| Support another class version | Version-aware interpretation and any required schema mapping; source version identity is retained | Unchanged when its values compose the existing shapes |
| Add a collection transport mode | Physical interpretation/codec and capability coverage, including structural dependencies | Unchanged |
| Support handwritten serialization | Registered codec declares a logical interpretation and supplies the shared values/buffers; writing is a separate capability | Unchanged when decoded values compose the existing shapes |

Codecs still implement real encoding differences. The structural model localizes
that work; it does not infer arbitrary C++ serialization or promise arbitrary
projection through unsplit objects.

## Completion and follow-on decisions

The shared model decision is resolved. Detailed Rust interfaces, trait dispatch,
buffer ownership, chunking, reference handles, memory-budget policy, and writer
layout choices are follow-on decisions already covered by the map's streamer,
projected-access, pipeline, and writer tickets.

The compatibility ticket will name exact admitted producers, shapes, class
versions, and codecs, then choose a representative acceptance corpus against
this model. Representability is broader than first-milestone implementation.

## Evidence

- [TTree wire constraints](../research/ttree-wire-constraints.md).
- [RNTuple format constraints](../research/rntuple-design-constraints.md).
- [TClonesArray source investigation](../research/tclonesarray-type-model.md).

These notes distinguish sourced constraints from design proposals and producer
readback observations. Implementation and performance measurements remain ahead.
