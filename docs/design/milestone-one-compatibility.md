# Milestone-one compatibility

Decision ticket: [Define milestone-one compatibility and acceptance corpus](https://github.com/denehoffman/froot/issues/4).

The shared type model is [resolved](https://github.com/denehoffman/froot/issues/5#issuecomment-6114541852).
The user confirmed this contract and approved its documentation commit on
2026-10-11. The canonical decision is the [resolution comment](https://github.com/denehoffman/froot/issues/4#issuecomment-6114688680).
This document is its local design asset. Implementation and fixture generation
follow separately.

## Producer and file profile

- ROOT 6.40.04 is the first verified producer and readback oracle. Producer
  release and serialized class versions remain distinct compatibility inputs.
- Finalized, self-contained TTree files; multiple trees and named objects in
  root/nested directories. Read key cycles, defaulting to the latest while
  permitting explicit older-cycle selection.
- Initially write new files and finalize them for ROOT readback. Equivalent
  values, supported types, and metadata are required; reproducing the input's
  exact physical layout is not required.
- Every producer fixture records observed layout and on-file class/version
  inventory. Requested split levels are not proof of actual splitting.
- Support the producer's ordinary 32-bit and 64-bit offset encodings and mixed-
  width records. Header and individual record versions select their widths
  independently. Small ordinary TTrees already use 64-bit basket seek fields.
  Validate large-offset seeks with generated fixtures rather than committing
  huge binaries.

## Data families

| Family | Initial contract |
| --- | --- |
| Primitives | Boolean, signed/unsigned standard 8/16/32/64-bit integers, f32/f64 |
| Primitive arrays | Fixed arrays, counted arrays, fixed inner dimensions/shared counters, and multi-leaf branches |
| STL collections | Vectors of supported primitives and std::vector<TLorentzVector> |
| Strings | std::string, TString, and character-string leaves; preserve representable contents without requiring UTF-8 |
| Physics objects | TLorentzVector class version 4 and TVector3 version 3, standalone and in events |
| Automatic classes | Representative metadata-described class with inheritance and nested values; generic support composes admitted shapes/encodings |
| Custom serialization | Deliberately handwritten test streamer in two class versions produced with pinned ROOT, exercising registered extension/version dispatch |
| TClonesArray | Current version 4; representative TLorentzVector and automatically streamed TObject-derived elements |
| UserInfo | TTree TList with TNamed, TObjString, and numeric TParameter objects; preserve order, entry options, names/titles, numeric types, supported aliases/null references |
| Named objects | Supported objects stored in directories alongside datasets |

The strings/arrays named above have distinct source schemas and wire encodings.
They use the shared structural vocabulary; no assumption equates them physically.

## Collection layouts

Read dense clones arrays through the three ordinary routes: objectwise,
memberwise/bypass, and genuinely split master-count/member branches. Producer
fixtures collectively establish those capabilities with actual supported
element/layout combinations; they do not assume every class can split.

Read sparse slots only through verified objectwise layouts, preserving null
positions and serialized extent, including explicitly declared trailing nulls.
Allocation capacity and native pointer addresses are not event content.

The initial clones-array writer uses objectwise encoding. Memberwise/split
clones-array writing belongs to a later expansion. It must not compact sparse
slots or replace them with default objects.

## Compression and unsupported content

Read uncompressed data plus zlib, LZ4, ZSTD, and LZMA. Initially write uncompressed
and zlib data. Capability reporting distinguishes discovery, reading, and writing
for the actual source interpretation.

Unrelated unsupported content does not prevent supported field projection when
the required structural information is available. Requesting an unsupported
field/feature or a required unsupported dependency produces an explicit error.
Unknown critical structural features can prevent discovery. Never silently
substitute or discard values.

## Acceptance corpus

Use small diagnostic fixtures isolating mechanisms plus a realistic mixed
workflow file containing events, collections, UserInfo, directories, and named
objects. Record exact producer/build, dictionary sources, on-file class versions,
observed branches/leaves/layouts, compression, and expected values.

Commit small pre-generated ROOT files together with generator sources and
machine-readable manifests. Generate larger workloads and large-offset files
on demand. Routine reader tests consume the committed fixtures without ROOT;
regeneration and writer interoperability checks use the pinned development
shell. The corpus is planned here; fixture generators and Rust tests are not
implemented during this design session.

### Fixture families

| Family | Required evidence |
| --- | --- |
| Primitives and arrays | Every admitted width/signedness, boolean, numeric boundaries, fixed dimensions, counted arrays/shared counters, and multi-leaf branches |
| Strings | Distinct std::string/TString/character-leaf encodings, empty and non-UTF-8 contents, length boundaries, and embedded zero bytes where representable |
| Physics objects | Standalone and event TLorentzVector 4/TVector3 3, unsplit and actual producer splitting, plus std::vector<TLorentzVector> |
| Automatic user class | Dictionary-defined class with inherited and nested value fields, demonstrating metadata-driven interpretation and genuine splitting |
| Custom class versions | Two dictionary/source versions with deliberately handwritten serialization, proving registered codec and version dispatch |
| Dense clones arrays | Empty/singleton/many slots, changing counts, and collective objectwise/memberwise/split coverage using supported element/layout combinations |
| Sparse clones arrays | Objectwise holes at initial/middle positions, explicit trailing null extent, and a sparse event after a dense event; no stale prior-event values |
| Metadata and directories | Absent/empty/heterogeneous UserInfo, supported aliases and null references, list options/order, named objects, nested directories, multiple trees, and readable key cycles |
| Compression | Actual uncompressed/zlib/LZ4/ZSTD/LZMA payload coverage; inspect blocks rather than assuming the requested setting produced compressed bytes |
| File addressing | Mixed record widths in small files, 64-bit header/record variants, and generated files exercising large-offset seeks; validate controlled generators by ROOT reopen |
| Integrated workflow | Mixed event/collection/metadata file covering projected batched reading and equivalent new-file writing; include the TTree RDataFrame producer/consumer workflow |

These are representative diagnostic families, not an exhaustive Cartesian
product of every class, layout, codec, and boundary condition. Add combinations
when interactions or regressions justify them; do not infer untested transport
capabilities merely because a class or logical shape is understood.

### Value and interoperability gates

Require exact integer and byte contents and ordinary f32/f64 bit patterns.
Floating fixtures include signed zero, infinities, and NaNs; manifests record
bits so textual conversion cannot obscure expected values. Explicitly converted
views are checked against their declared conversion rules.

Read the same accepted event ranges through different valid batch partitions,
typed views, dynamic views, and supported projections. Values and metadata must
agree. Exercise empty datasets, changing collection lengths, unequal branch
basket boundaries, final partial baskets, and entries larger than a nominal
basket target. Oversized-event memory policy and quantified performance gates
remain with the pipeline/performance decisions.

ROOT readback is mandatory for valid producer fixtures and finalized froot
output. Verify values, admitted type/class identity, collection extent/holes,
and supported metadata. Physical basket sizes/layout need not match the input.
Use a fresh or correctly reset ROOT object context when comparing sparse values.
Uproot supplies an independent check where it supports the feature.

### Negative corpus

Derive traceable invalid variants from valid fixtures: truncated records,
inconsistent counts/lengths, invalid offsets, unsupported codecs/critical
features, and an unsupported custom-streamer version. Assert contextual errors
without panics or fabricated values. Validate sizes/ranges before using them;
precise memory-budget and error-interface mechanics remain later decisions.

Also include valid files with unrelated unsupported branches. Supported
projections remain usable when the required structural dependencies are safe;
requesting unsupported content reports its limitation. Malformed files are not
required to survive ROOT readback.

Each small fixture's manifest identifies its producer, source/dictionary inputs,
on-file type/version inventory, observed layout, compression, expected values,
and artifact integrity hash. A mutation identifies its base fixture and invalid
condition. ROOT timestamps/UUIDs do not impose byte-identical regeneration;
reproduced contents and observed profiles must match the declared expectations.

The two custom test-class versions do not imply historical ROOT-release
compatibility. Exact infrastructure class versions follow the pinned producer
inventory; older versions enter the verified matrix with their own fixtures.

## Deferred compatibility

- Historical ROOT releases and historical TLorentzVector/TVector3 versions.
- Other nested variable-length collections, pointer-rich classes, arbitrary
  cyclic object graphs, and persistent TRef resolution.
- Reduced-precision ROOT numeric encodings and unverified specialized basket
  features.
- Chains, friend-tree joins, external branch files, unfinished-file recovery,
  and existing-file modification.
- RNTuple as the subsequent major storage milestone, considered by the shared
  model throughout this design.

## Related assets

- [Shared type model](type-model.md).
- [TTree wire constraints](../research/ttree-wire-constraints.md).
- [TClonesArray research and producer readback](../research/tclonesarray-type-model.md).
- [ROOT 6.40.04 basket key-width selection](https://github.com/root-project/root/blob/v6-40-04/tree/tree/src/TBasket.cxx#L60-L71).
- [ROOT 6.40.04 file-header width selection](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TFile.cxx#L2678-L2701).
- [ROOT 6.40.04 per-key width selection](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TKey.cxx#L649-L674).
