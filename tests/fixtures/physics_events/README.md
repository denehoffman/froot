# Unsplit physics event qualification

Ticket [#27](https://github.com/denehoffman/froot/issues/27) reads unsplit
TLorentzVector 4 and TVector3 3 event fields through reusable class plans and
retained structural batches. Runtime format interpretation is Rust. ROOT is a
pinned external producer/readback oracle.

`producer.cxx` creates finalized uncompressed `events.root` and `empty.root`.
It requests split level zero and inventories the actual emitted TBranchObject
version 1 layout, TLeafObject 4, tree/branch entries and basket extents. ROOT
reopens without recovery and checks every coordinate, energy, unique ID,
reference bit and scalar sibling. The 19-entry fixture has different p4/v3 basket
boundaries; six-row Rust batches cross those boundaries. The manifest records
literal expected rows, binary hashes/sizes, configuration and pinned environment.

```sh
direnv exec . python3 tests/fixtures/physics_events/generate.py
direnv exec . python3 tests/fixtures/physics_events/generate.py --verify
python3 tests/fixtures/physics_events/generate.py --check
```

Generation replaces fixtures/manifest. Verification performs independent ROOT
readback of the committed files and compares inventory/hashes. Hash checks and
the routine Rust integration tests require no ROOT installation. The affected
i32 writer's existing fresh-output ROOT verification is retained separately.

## Actual representation and contexts

Each virtual object leaf writes a u8 class-name length, those exact bytes and a
NUL, followed by the actual object's own streamer. TLorentzVector has a counted
version-4 envelope; nested TVector3 uses its own counted version-3 envelope; each
TObject base has its own uncounted version-1 header. The standalone
[physics qualification](../physics/README.md) records these class bodies.

Persisted TBasket 3 uses a large TKey 1004 inside the small-file container.
`fLast` ends the entry data and locates the appended offset table: u32 entries+1,
the entries' absolute serialized-buffer offsets, and the producer's unused zero
slot. The final entry ends at `fLast`. All starts must be strictly ordered and
within data; the table must exactly fill the admitted uncompressed record.
Generated offsets, displacement arrays, embedded baskets and I/O feature bits
are not admitted. No ROOT repair or missing-offset synthesis is attempted.

TBranch Fill/GetEntry reset the buffer map for each entry when used. Entry
offsets bound each interpretation; batch and basket boundaries do not reset an
admitted cross-entry identity. No reference graph is supported by this slice:
its physics members are embedded values, and persistent-reference bits or an
unexpected runtime class/version fail explicitly. Null object sentinels and
runtime derived classes are not fabricated as complete physics records.

The actual StreamerInfo list also contains a `listOfRules` TList with TObjString
schema-evolution declarations. The catalog retains these original strings and
standard Base/BasicType/Object/ObjectAny/ObjectPointer/String/BasicPointer/STL
member descriptions, including counter/STL properties. It never executes C++
rules and does not infer payload support from those descriptions.

Pinned ROOT tag `v6-40-04`, commit
`1211eda93010f26710eafd527d1e66921bffdf8e`:

- [TLeafObject](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/src/TLeafObject.cxx)
  establishes virtual class prefixes, object streamer calls and null sentinels.
- [TBranchObject](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/src/TBranchObject.cxx)
  supplies the branch's class name and TBranch base metadata.
- [TBranch](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/src/TBranch.cxx)
  establishes per-entry map reset and entry-offset selection.
- [TBasket](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/src/TBasket.cxx)
  writes offset arrays after `fLast` and reads optional displacement arrays.

## Public verification seams

`tests/physics_events.rs` uses the user-approved TTree preparation/batch reading,
registry, retained Record views and ByteSource adapter seams. Expected values
come from the producer's independent numeric corpus. Row and borrowed native
column values agree, and explicit TObject bases retain their fields. Tests cover
empty/ranged reads, retained lifetime and no hidden I/O, source/interpretation
provenance, scalar siblings, pressure/shrinking/retry, original source failure,
and an external codec omitting a required value.

Traceable corruptions modify committed producer bytes at manifest locations:
duplicate basket offsets, an unsupported basket flag, a short object frame,
a different runtime class prefix, and event 6's nested TVector3 selector.
Unsupported selectors stop at the exact entry with no codec fallback. Partial
working batches are discarded, earlier batches remain usable, and the reader
does not skip or retry interpretation errors. Malformed variants are not
required to survive ROOT readback. Private parser helpers are not test seams.

This qualifies one selected object field, the observed unsplit object-leaf
transport and literal physics versions. Broader branch classes, split/memberwise
physics, pointer/reference graphs, arbitrary metadata-derived decoding,
compression, multi-field projection and physics writing remain later tickets.
