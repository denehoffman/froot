# froot requirements for GlueX event I/O

This is the compatibility checklist for using froot as the native ROOT-file
backend of gluex-rs. The evaluation used froot `cfb5e65`. The integration
must build and run without a CERN ROOT installation. An independent ROOT
installation is useful for producing fixtures and checking file interchange.

## What already works

- On ROOT 6.40.04 producer files, froot opened a mixed scalar and counted-array
  AmpTools `kin` tree, decoded the counted arrays, and skimmed it from its source
  schema. Independent ROOT and uproot readback agreed on branch types, shared
  count-leaf identity, four-vectors, and signed weights.
- A scalar FSRoot-style `nt` skim passed readback. froot's three
  `clones_split` tests passed for its qualified dense split layouts.
- froot already has projection, bounded event batches, memory accounting,
  path-staged publication, and a counted-tree writer. The work below extends
  those facilities to the actual files and entry points used by gluex-rs.
  [Writing guide](../book/guide/writing.md) · [Object and metadata support](../book/reference/objects.md)

## 1. Qualify historical ROOT containers and TTree metadata

The file header currently admits only version integers `64004` and
`1064004`. The following inputs were rejected before key discovery.
[File header parser](../../src/container.rs#L45)

| Input | Stored file version | What a header-only probe reached |
| --- | ---: | --- |
| Native GlueX run 31057 Analysis Tree | 63220 | Key discovery passed. TTree metadata class version was rejected. |
| gluex-rs Analysis Tree and Thrown Tree fixtures | 64000 | The trees opened. Analysis Tree `TMap` and one `TList` item were unavailable. |
| Native AmpTools counted-array fixture | 63006 | Key discovery passed. TTree metadata class version was rejected. |
| AmpTools file written by gluex-rs with uproot | 62400 | The directory index had unconsumed key-list bytes. |
| FSRoot file written by gluex-rs with oxyroot | 63002 | Key discovery passed. TTree metadata class version was rejected. |

The probe changed the version integer on disposable copies and left the
record payloads intact. Use the original files to qualify compatibility.
For each failing case, identify the exact serialized class, class version,
and framing difference. Then admit that layout in the relevant container
or class decoder. Exercise small and wide offsets, compression, and
malformed metadata where the affected wire layout differs.

**Acceptance.** On the original fixture bytes, enumerate the exact tree
keys and entries, resolve branch names and types, and decode complete
events. Keep traceable errors for malformed containers and unsupported
class versions. Preserve the existing 6.40.04 corpus.

## 2. Decode native GlueX event projections and user info

Support the `TBranchObject` and `TBranchElement` shapes actually found in
GlueX production, including the `TLorentzVector` and `TVector3` member
layouts and counted collections used by Analysis and Thrown Trees. One
6.40.04 split-clone test tree with a `ComboP4` branch was rejected by the
projection reader even though the qualified split corpus passed. Record
the failing branch hierarchy and StreamerInfo before adding a decoder
case. Compare values and collection boundaries against an independent
reader. [Qualified split profile](../../tests/fixtures/clones_split/README.md)

Add a decoder for the ROOT `TMap` variant used inside `TTree::load_user_info()`.
Start with the bounded, ordered key/value entries and `TObjString` pairs
needed by GlueX. Preserve nulls and object references where the admitted
wire format permits them. Qualify nested `TList` targets and keep
unsupported targets observable with their class and position. A supported
6.40.04 test file already exposed a `TMap` entry as unavailable.
[UserInfo reader](../../src/ttree/user_info.rs#L285)

**Acceptance.** Match the current uproot projection on a native Analysis
Tree and a representative native Thrown Tree. In the Analysis Tree,
recover the reaction slot and PID maps and `MiscInfoMap["Target__CenterZ"]`
(`65.124 cm` on run 31057). Preserve eventwise collection lengths and
order, combo counts and indices, fitted and measured vectors, integer
run/event identifiers, and RF and fit scalars. Resolve each combo's
indices to the corresponding shared beam, charged, and neutral object.
Test uneven and empty collections, differing basket boundaries, and
out-of-range indices. In the Thrown Tree, verify particle IDs, order,
parent indices, and four-vector values. Field and entry errors should
identify the affected branch and range.

## 3. Declare complete event-output schemas from scratch

The existing source-schema skim proves the required mixed AmpTools layout
can be serialized. Expose writer declarations for the same layout when the
caller has only an event schema or arrays. An AmpTools `kin` tree needs
independent scalar `Float_t` branches `E_Beam`, `Px_Beam`, `Py_Beam`,
`Pz_Beam`, and `Weight`. It also needs four `Float_t` final-state leaves
whose `fLeafCount` references a single `Int_t` `NumFinalState` leaf.
The distinct scalar branches and counted arrays need to coexist in one
declared tree. [Counted writer](../../src/writer/counted.rs#L431) · [Tree targets](../../src/writer/multi.rs#L53)

Use the same declaration mechanism for FSRoot `nt` with independent
`Double_t` beam, numbered final-state, and weight branches. Support a tree
name, branch prefix, and weight branch chosen by the caller. Preserve one-
and multi-particle layouts and the existing option to encode AmpTools
photon polarization in the transverse beam fields in the GlueX adapter.

**Acceptance.** Write empty and nonempty trees from batch input, with
multiple appends and independent basket boundaries. Check the types,
relative order, signed weights and count-leaf identity in ROOT and
uproot. Read the AmpTools output with the Hall D AmpTools reader and
compare the event vectors and weights. Check that malformed late input
and cancellation preserve any previous destination, with no partial
tree published.

## 4. Fit the laddu batch and thread boundary

A compile check confirmed that froot's file reader and path writer
are thread-confined. laddu's sources, returned batch iterators, and
sinks have `Send` requirements. A gluex-rs adapter can open and retain the
froot handle inside an owning worker, with bounded channels carrying
owned event batches or write commands. If the library later offers
sendable handles, that would also satisfy the adapter boundary.
[File ownership](../../src/container.rs#L703) · [Path writer](../../src/writer/path.rs#L147)

**Acceptance.** Exercise the public gluex-rs streaming entry points
with several batch sizes. Check exact row order, early consumer drop
and cancellation, end-of-stream errors, and per-file finalization.
Bound queue memory and account for the decoded batch while copying it
into laddu. Keep the existing Rust-only installation contract.

## Migration order

Qualify historical container and tree decoding and add the writer
declarations as independent work. A full scalar FSRoot round trip is
the first integration target. The mixed counted AmpTools writer is the
next target. Switching the Analysis and Thrown Tree readers requires the
native projections and user-info parity above. Use ROOT and uproot as
independent reference readers during qualification.
