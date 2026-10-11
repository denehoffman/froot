# TClonesArray and a compositional ROOT type model

Research date: 2026-10-11. Exact reference release: ROOT tag `v6-40-04`. This note records source constraints for the compatibility/type-model design session; it does not choose Rust APIs or user policies. A throwaway ROOT 6.40.04 producer/readback experiment was generated entirely in `/tmp`; observations appear below.

## Logical contents and preserved identity

`TClonesArray` owns slots holding objects of one class. It is not a heterogeneous list of independently tagged object pointers. ROOT requires the contained class to derive from `TObject` with that base at offset zero; `SetClass` records the class and enables streamer bypass by default. The array has a name, slot extent, and lower-bound metadata. Its current serialized class version is **4**. Empty slots can exist (`RemoveAt`, `Compress`), so a logical sequence must not silently compact occupied elements when the supported wire layout preserves holes. ROOT's object-memory reuse mechanism (`fKeep`, placement construction, `Clear`) is an in-memory optimization; it is not a separate event-data value type. [Exact class declaration](https://github.com/root-project/root/blob/v6-40-04/core/cont/inc/TClonesArray.h#L29-L88), [SetClass](https://github.com/root-project/root/blob/v6-40-04/core/cont/src/TClonesArray.cxx#L650-L696), [Compress](https://github.com/root-project/root/blob/v6-40-04/core/cont/src/TClonesArray.cxx#L328-L358).

Inference for design: scalar/record/sequence/nullable-slot composition can describe these values, provided ROOT class identity, base-class identity, versions, collection kind, name, and indexing metadata survive separately. Losing the collection kind would lose the information needed to write a `TClonesArray` rather than a `std::vector`. A homogeneous nullable-slot sequence is a possible logical description, not a prescribed Rust representation.

## Three physical routes for similar logical values

| Physical route | ROOT source behavior | Constraint on interpretation |
| --- | --- | --- |
| Unsplit, bypass disabled | Serialized array header, then one presence byte per slot and `StreamObject` for each occupied slot | Explicit holes; element streamer framing/versions matter |
| Unsplit, bypass enabled | Same array header, then `WriteClones` / `ReadClones` executing memberwise actions for the contained class | Values appear member by member across the collection, not a concatenation of complete object buffers |
| Split tree collection | Master branch writes an `Int_t` count; member subbranches hold values for that count | Branch metadata and counter dependencies reconstruct the sequence and records; ordinary array-object header is not repeated in each member branch |

The unsplit array streamer writes `TObject`, the array name, `"classname;version"`, slot extent (`GetEntriesFast()`), and lower bound. Ordinary insertion/removal sets this extent through the last occupied slot, but explicitly declared trailing null slots are possible (`SetLast`), as verified below. Bypass mode is persisted in the array's `TObject` bits, so the reader can choose the actual mode. Its byte-count envelope closes the array. Historical array versions have different header conditions and a legacy bypass bit; current producer support alone does not establish those old layouts. [Exact array streamer](https://github.com/root-project/root/blob/v6-40-04/core/cont/src/TClonesArray.cxx#L744-L907).

`TBufferIO::ReadClones` chooses the contained class's `StreamerInfo` using the recorded element version and runs `GetReadMemberWiseActions(kTRUE)`; `WriteClones` uses the corresponding write actions. This is direct evidence that element version/schema and memberwise transport are independent concerns. [Exact memberwise buffer routes](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TBufferIO.cxx#L368-L393).

Tree collection branches have `fType = 3`, `fClonesName`/class metadata, and member subbranches of type 31. Their read and write paths use a master count and action sequences on the collection elements. [Split initialization](https://github.com/root-project/root/blob/v6-40-04/tree/tree/src/TBranchElement.cxx#L750-L844), [split write](https://github.com/root-project/root/blob/v6-40-04/tree/tree/src/TBranchElement.cxx#L1625-L1675), [split read](https://github.com/root-project/root/blob/v6-40-04/tree/tree/src/TBranchElement.cxx#L4513-L4582).

Inference: the three routes should be tested as physical capabilities, rather than assuming three unrelated logical collection types. A decoder that understands only per-object framing cannot interpret memberwise data by looping over that decoder.

## Holes, aliases, and graph semantics

Only the bypass-disabled `TClonesArray::Streamer` route above writes presence bytes. The bypass-enabled read route constructs every slot before applying memberwise actions. Split read similarly calls `ExpandCreateFast(count)`. The primitive memberwise write loop dereferences each slot's object pointer and emits each value; it contains no presence bitmap. Thus this source does **not** justify promising hole preservation in memberwise or split output. It suggests that ordinary dense collection fixtures should establish these routes, and sparse fixtures should use the explicitly nullable objectwise route. An actual producer/readback experiment is needed before assigning any broader hole guarantee. [Array read/write branches](https://github.com/root-project/root/blob/v6-40-04/core/cont/src/TClonesArray.cxx#L810-L901), [memberwise primitive write loop](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TStreamerInfoActions.cxx#L2597-L2606), [split slot construction](https://github.com/root-project/root/blob/v6-40-04/tree/tree/src/TBranchElement.cxx#L4537-L4545).

The array's supported insertion API constructs an object in its reserved slot; arbitrary pointer assignment into a slot is explicitly disallowed. The bypass-disabled element route invokes the element's streamer directly (`TBufferFile::StreamObject(TObject*)`), rather than the generic `WriteObjectAny` protocol for each element. This collection therefore does not inherently require that repeated entries alias the same external object. Pointer/reference members *inside* contained classes can still need buffer-local alias handling or persistent `TRef` machinery, according to those classes' own streamers. These are separate features from ordinary homogeneous value collections. [Slot API contract](https://github.com/root-project/root/blob/v6-40-04/core/cont/src/TClonesArray.cxx#L910-L947), [StreamObject](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TBufferFile.cxx#L3211-L3245).

## Custom streamers, split layouts, and inheritance

For a top-level unsplit `TClonesArray`, `TTree::Bronch` builds a **TBranchObject**, and disables bypass if the contained class advertises a custom member streamer. For a requested split collection it warns about a custom streamer and uses the split branch path. Thus a first reader covering ordinary ROOT production must not infer that all object collections use only `TBranchElement`; nor should it infer a byte layout merely from the class name or requested split level. [Exact branch selection](https://github.com/root-project/root/blob/v6-40-04/tree/tree/src/TTree.cxx#L2463-L2485), [split constructor path](https://github.com/root-project/root/blob/v6-40-04/tree/tree/src/TTree.cxx#L2547-L2560).

ROOT's canonical clones-array tutorial explicitly restores bypass for `TLine` after branch creation because its current version can use the automatic streamer despite the class's custom-streamer classification. That is a concrete counterexample to treating the class-level custom-streamer flag as a complete physical-format discriminator. [Exact tutorial](https://github.com/root-project/root/blob/v6-40-04/tutorials/io/tree/tree123_clonesarray.C#L35-L48).

Generally `TClass::CanSplit` rejects external/member custom streamers unless explicitly overridden. It also restricts some nested/pointer/string collections. Split collection unrolling may **elide base-class nodes**, leaving an incomplete branch hierarchy. Class `StreamerInfo`, base elements, and branch element IDs remain relevant to reconstructing inherited records; parsing dotted branch names alone is insufficient. [Exact CanSplit](https://github.com/root-project/root/blob/v6-40-04/core/meta/src/TClass.cxx#L2323-L2396), [base-class elision](https://github.com/root-project/root/blob/v6-40-04/tree/tree/src/TBranchElement.cxx#L6325-L6344).

The metadata-driven path can describe ordinary inherited records and nested values, but an arbitrary custom C++ streamer is executable serialization logic. A new user class with an automatic streamer need not require a new logical value variant. A custom byte encoding can require a registered decoder/encoder even when its decoded value uses exactly the same record/sequence structures as other classes. This is an inference from the distinct source paths above, not a promise of universal automatic decoding.

## Producer corpus implications and open policy choices

For practical coverage, the corpus should distinguish at least:

1. Dense empty/singleton/many-element arrays, including shrinking/growing counts between events, with a simple automatically streamed `TObject`-derived class.
2. Unsplit bypass-enabled and bypass-disabled arrays of that same class; inspect branch kind and mode bits.
3. A genuinely split array of that class, with both inherited fields and a nested value, inspecting the actual branch tree and master-count links.
4. `TClonesArray<TLorentzVector>` in actual layouts ROOT produces, rather than assuming every requested split level results in the same structure.
5. Sparse objectwise arrays with holes at the beginning/middle and after a preceding dense event; confirm index and null-slot behavior using ROOT readback. Distinguish explicitly declared trailing null slots from trailing allocation capacity: only declared extent is streamed.
6. A custom-streamed contained class whose registered decoder demonstrates that custom wire logic can feed the common logical structures, if custom-extension coverage is part of milestone one.
7. froot-created files reopened by ROOT for values, element class/version, collection identity, count, array name, and sparse positions in the supported writer mode.

These are distinct capabilities, not a proposed requirement to write every input layout. User choices still needed: whether the first writer emits only objectwise clones arrays or also memberwise/split; which sparse layout is guaranteed; whether the acceptance user class includes inheritance; and what custom-streamer extension demonstration belongs in the first milestone. The source investigation does not settle those choices.

The next type-model session should test whether adding an automatic user class, a new class version, a new collection wire mode, and a custom streamer can each be accommodated without changing the already-established logical shape categories. Their extension points differ. A finite set of compositional shapes reduces per-class special cases; it does not remove physical encodings, schema evolution rules, or unknown-feature rejection.

## Empirical sparse-slot verification with ROOT 6.40.04

Temporary macro: `/tmp/froot_clones_sparse.C`; temporary output file: `/tmp/froot-clones-sparse.root`; ACLiC output also lives in `/tmp`. Command, with `/tmp` as the working directory:

```sh
rtk proxy direnv exec /home/dene/research/froot root -l -b -q '/tmp/froot_clones_sparse.C+'
```

The command exited successfully and printed `PRODUCER ROOT=6.40.04`. It constructs `TClonesArray("TNamed", 16)` named `custom_array_name`, explicitly disables bypass, and puts `TNamed("A", "alpha")` in slot 0 and `TNamed("B", "beta")` in slot 2. It constructs and then removes slot 7 to test normal extent trimming. The direct named object is written with `TFile::WriteObject`. A second named object calls `SetLast(7)` before writing to test explicitly declared trailing null slots. The unsplit tree branch is created with `tree.Branch("items", &arr, 32000, 0)`; it prints `TBranchObject` and `AutoDelete=1`. The tree contains a dense first event `[D0,D1,D2]`, then sparse `[A,null,B]`.

| Observation | Slots | `GetEntriesFast()` | `GetEntries()` | Capacity |
| --- | --- | --- | --- | --- |
| Direct array before write, after removing slot 7 | `[A,null,B]` | 3 | 2 | 16 |
| Direct array freshly reopened | `[A,null,B]` | 3 | 2 | 3 |
| Direct array with explicit `SetLast(7)`, before write | `[A,null,B,null,null,null,null,null]` | 8 | 2 | 16 |
| Explicit trailing-extent array freshly reopened | `[A,null,B,null,null,null,null,null]` | 8 | 2 | 8 |
| Tree sparse event freshly read | `[A,null,B]` | 3 | 2 | 3 |
| Tree sparse event read after dense event, default auto-delete | `[A,null,B]` | 3 | 2 | 3 |
| Tree sparse event read after dense event, `SetAutoDelete(false)`, without clearing | `[A,D1,B]` | 3 | 3 | 3 |
| Same reused array cleared before reading sparse event | `[A,null,B]` | 3 | 2 | 3 |

Every freshly reopened/default-auto-delete observation retained the name `custom_array_name` and bypass disabled. Thus objectwise ROOT storage actually preserves null positions and declared extent; allocation capacity is not that extent and is not preserved. `GetEntries()` counts occupied slots, whereas `GetEntriesFast()` is the stored extent and can differ. `RemoveAt` trims a removed last occupied slot; `SetLast` can explicitly retain a larger extent until later mutations recalculate it. [GetEntriesFast](https://github.com/root-project/root/blob/v6-40-04/core/cont/inc/TObjArray.h#L57-L62), [RemoveAt trimming](https://github.com/root-project/root/blob/v6-40-04/core/cont/src/TClonesArray.cxx#L583-L601), [SetLast semantics](https://github.com/root-project/root/blob/v6-40-04/core/cont/src/TObjArray.cxx#L766-L782).

The reused-array result is an important ROOT-reader state caveat, not evidence that the file omitted the null: bypass-disabled `TClonesArray::Streamer` reads a presence byte and populates the slot only when nonzero; it does not clear an existing slot on the zero branch. Fresh/default-auto-delete reads and an explicit `Clear` reproduce the stored null correctly. `TBranchObject` sets auto-delete for the pointer-to-pointer branch used here. froot's event decoding must not leak prior-event values into explicitly absent slots. [Presence-byte read loop](https://github.com/root-project/root/blob/v6-40-04/core/cont/src/TClonesArray.cxx#L844-L860), [branch auto-delete default](https://github.com/root-project/root/blob/v6-40-04/tree/tree/src/TBranchObject.cxx#L139).

Scope of empirical evidence: one current built-in contained class (`TNamed`), direct named-object storage, and an unsplit `TBranchObject` tree, with bypass disabled. No sparse memberwise or split cases were executed because the inspected primitive/member action routes dereference each slot without an absence encoding. This result does not establish arbitrary contained-class streamers, historical versions, nonzero lower bounds, reference graphs, or sparse split storage.

Factual compatibility boundary: it is sound to guarantee preservation of stored null positions and declared slot extent for supported **objectwise** clones-array layouts. An encoder receiving sparse slots must choose a verified encoding capable of expressing them, or refuse the requested memberwise/split representation; replacing holes with default-constructed objects or compacting them would change the logical content. Allocation capacity, pointer addresses, and ROOT's memory-reuse mechanism are not serialized content guarantees.
