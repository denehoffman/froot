# TTree wire layouts and versioned streamer constraints

Research date: 2026-10-11. Supports [Document TTree wire layouts and versioned streamer constraints](https://github.com/denehoffman/froot/issues/2). This note supplies format evidence and a fixture checklist for the compatibility decision; it selects no Rust API or release policy.

## Evidence boundary

The development shell resolves ROOT to `/nix/store/imkj12ga9lnks5ysmzxszkxp26mbv015-root-6.40.04`. Its installed headers were inspected for class declarations. Most linked implementation evidence is the official **6.40 family** reference, which is not an exact patch-pinned source archive. The TVector3 implementation citation is explicitly **6.38** because the corresponding 6.40 source page was unavailable. Uproot source links are its mutable **main** branch as retrieved on the research date; they describe that implementation, not every uproot release or every legal ROOT file. Pin producer releases and source revisions in the future fixture manifest.

No files were generated or measured, and no exact physical TLorentzVector branch layout was observed in this investigation. Existing broad context is in [root-io-scope.md](root-io-scope.md); the new evidence below concerns storage mechanics and writing obligations.

## Storage units and addressability

**Established:** branches buffer their own entry data in baskets; a branch may have multiple leaves. A cluster covers a shared entry range across branches. Basket boundaries need not coincide across branches. Requested split level changes how objects are decomposed into member branches, rather than changing the meaning of an entry. [ROOT trees manual](https://root.cern.ch/manual/trees/).

**Established in 6.40:** `TBranch` indexes baskets with `fBasketEntry`, `fBasketSeek`, and `fBasketBytes`; `WriteBasketImpl` records each written basket's file position and byte length, and updates tree/branch byte statistics. Reading uses the corresponding seek and byte count. [TBranch source, basket lookup and WriteBasketImpl](https://root.cern.ch/doc/v640/TBranch_8cxx_source.html).

**Established in 6.40:** `TBasket::Streamer` writes a TKey first, followed by a basket version and basket metadata, including buffer size, entry-count/offset information and `fLast`. `GetEntryPointer` uses a per-entry offset when available, otherwise `fKeylen + entry * fNevBufSize`. Optional I/O bits can request generated offset maps; unrecognized critical feature bits cause ROOT to refuse deserialization. With offset generation enabled, ROOT can omit the offset map for suitable leaves, or persist a size array when it cannot generate the map. Displacement bookkeeping is another conditional field. [TBasket source, GetEntryPointer, Streamer and WriteBuffer](https://root.cern.ch/doc/v640/TBasket_8cxx_source.html).

**Independent implementation evidence:** uproot separates decompressed basket payload at `fLast - fKeylen`, interprets stored offsets relative to the key header, and has a distinct embedded-basket read path. Its source reports block-level compression information, including uncompressed baskets and ZLIB/LZMA/LZ4/ZSTD blocks. This is useful cross-check evidence, not proof that uproot covers every ROOT 6.40 I/O bit. [uproot TBasket reader](https://raw.githubusercontent.com/scikit-hep/uproot5/main/src/uproot/models/TBasket.py).

**Consequences inferred from these facts:** projected batch reads must locate each required branch independently, reconcile entry ranges, decompress the relevant baskets, and honor their actual entry-addressing mode. A caller's event batch is not necessarily a basket or cluster. Stored offset arrays are not a universal shortcut. Projection of a logical value may also require a counter branch or an unsplit parent object's bytes.

## Primitive values and variable-length arrays

**Established in 6.40:** a leaf can describe a scalar, a fixed number of values (`fLen`), or a dynamic primitive array (`fLeafCount`). Fixed and dynamic dimensions multiply; ROOT's documented example is count 3 times fixed length 2 yielding 6 values. `TLeaf::GenerateOffsetArrayBase` uses the counter dependency when constructing offsets. Thus a leaf title alone is not the complete schema. [TLeaf reference](https://root.cern.ch/doc/v640/classTLeaf.html), [TLeaf source](https://root.cern.ch/doc/v640/TLeaf_8cxx_source.html).

**Observable uproot writer layout:** its scalar dtype mapping includes signed/unsigned 8-, 16-, 32-, and 64-bit integers, boolean, float32 and float64; numeric multi-byte dtypes use big endian. A simple jagged branch is written as contiguous primitive values plus an offset table, with offsets adjusted by element width and key-header length. A separate int32 counter branch describes per-entry lengths. The writer emits TTree 20, TBranch 13, TLeaf 2, specialized TLeaf 1 and TBasket 3; extending can relocate a growing tree metadata block and update its basket indexes. These are concrete producer choices, not mandatory class versions for all writers. [uproot cascading TTree writer](https://raw.githubusercontent.com/scikit-hep/uproot5/main/src/uproot/writing/_cascadetree.py).

**Important separation:** `x[n]/F`-style counted primitive data, `std::vector<float>` object serialization, and collections of objects can all express a variable-length logical array but have different schemas and encodings. A jagged array emitted by uproot is not evidence of arbitrary STL-object writer support. Its writable-tree API documents a limited accepted type surface and cautions that very small baskets increase file overhead and read costs. [uproot WritableTree](https://uproot.readthedocs.io/en/stable/uproot.writing.writable.WritableTree.html).

**Established in 6.40:** `Float16_t` and `Double32_t` use specialized encodings influenced by range/bit-count metadata; they are not simply Rust binary16 or always plain float64. Ordinary scalar writes go through ROOT's typed buffer conversion routines. [TBufferFile encoding source](https://root.cern.ch/doc/v640/TBufferFile_8cxx_source.html), [typed buffer writes](https://root.cern.ch/doc/v640/TBufferFile_8h_source.html).

**Open contract questions:** whether milestone one includes multi-leaf branches, counted arrays with additional fixed dimensions, STL vectors, reduced-precision numeric encodings, strings, and all signedness variants. The already agreed term “variable-length arrays” does not settle these physical layouts.

## Objects, splitting and version dispatch

**Established declarations:** 6.40 headers declare TLorentzVector class version **4**, containing `TVector3 fP` and `Double_t fE`; TVector3 class version **3** contains three Double_t members. The installed 6.40.04 headers agree. These are logical members and class identities, not an asserted branch-name hierarchy. [TLorentzVector header](https://root.cern.ch/doc/v640/TLorentzVector_8h_source.html), [TVector3 header](https://root.cern.ch/doc/v640/TVector3_8h_source.html).

**Established 6.40 TLorentzVector implementation:** versions greater than 3 delegate to `ReadClassBuffer`. Versions 1–3 follow handwritten logic: stream TObject except for version 2, read x/y/z directly, assign those to fP, read fE, then check byte count. Current writing delegates to `WriteClassBuffer`. An old outer version therefore must not be decoded by blindly applying the current nested fP schema. [TLorentzVector Streamer source](https://root.cern.ch/doc/v640/TLorentzVector_8cxx_source.html).

**Established in the cited 6.38 TVector3 implementation:** versions greater than 2 delegate to `ReadClassBuffer`; older versions stream TObject only when the version is less than 2, then read fX/fY/fZ and check byte count. Writing delegates to `WriteClassBuffer`. This is evidence of the historical dispatch distinction, with no claim that this investigation verified the exact 6.40.04 implementation body. [TVector3 Streamer source](https://root.cern.ch/doc/v638/TVector3_8cxx_source.html).

**Established 6.40 splitting constraint:** `TClass::CanSplit` considers explicit splitability overrides, collection proxies, reference proxies, bases and streamer configuration. Its default checks reject custom external streamers and custom member streamers. Therefore a requested high split level is insufficient evidence that TLorentzVector, its nested TVector3, or a collection of either became component columns. [TClass CanSplit source](https://root.cern.ch/doc/v640/TClass_8cxx_source.html).

**Established metadata limit:** default serialization can use recursive StreamerInfo descriptions of persistent bases and members. Handwritten serialization may ignore that decomposition, even where StreamerInfo exists; internal TObject/TRef/TRefArray are cited examples. This older layout document is used only for that distinction, not for its historical compression/default statements. [ROOT file layout, StreamerInfo section](https://root.cern.ch/doc/v640/rootio.html).

**Inference:** class name, on-file class version/schema, nested versions, physical branch representation and registered custom codec are separate compatibility inputs. A class with a handwritten method can nevertheless delegate a particular version to schema-driven serialization. “Has custom streamer” is not alone proof that every version's bytes require handwritten decoding. Conversely, visible member metadata is not proof that every version is schema-driven.

## References and metadata are serialized data too

**Established 6.40 buffer references:** `WriteObjectClass` writes null tags, emits a reference offset for an already serialized object, or writes class identity and a new object with a byte count. It maps a new object before streaming its body to handle self references. `ReadObjectAny` similarly registers the object before decoding its members. These are buffer-local object/class bookkeeping requirements, not serialized native memory addresses. [TBufferFile object map implementation](https://root.cern.ch/doc/v640/TBufferFile_8cxx_source.html).

**Established 6.40 persistent-reference distinction:** TRef resolves through object unique IDs and TProcessID identities, potentially across files. Referenced TObject serialization includes process-ID bookkeeping; omitting its TObject streamer breaks that mechanism. The documentation also describes optional action-on-demand behavior, which can execute C++ code. Reading IDs is different from reproducing those executable actions. [TRef reference](https://root.cern.ch/doc/v640/classTRef.html).

**Established 6.40 attachment points:** TTree persists `fUserInfo` as a `TList*` and separately has optional `fBranchRef` supporting a TRefTable. Named directory objects are written through the directory/key interface. Supporting UserInfo consequently entails list/object serialization and its member classes, not only extracting text attributes. [TTree header](https://root.cern.ch/doc/v640/TTree_8h_source.html), [TDirectoryFile writing source](https://root.cern.ch/doc/v640/TDirectoryFile_8cxx_source.html).

**Open contract questions:** which UserInfo member classes must round-trip; whether metadata preserves object identity, options and ordering; how unknown custom objects are surfaced; whether persistent TRef/TRefArray resolution belongs to milestone one. Basic pointer maps within supported metadata do not imply full persistent-reference or C++ execution support.

## Incremental writer obligations

The following list is a checklist inferred from the preceding implementations, rather than an assertion that a Rust writer must call ROOT APIs:

1. Declare compatible tree, branch, leaf and object schemas, class versions and count dependencies; write exactly the bytes those declarations describe.
2. Emit framed basket records with compression, entry counts and the chosen entry-addressing mode. Keep valid branch entry ranges, seeks, lengths and totals as baskets accumulate.
3. Persist a usable tree metadata/header object and directory key entry; close out the final partial baskets. If cluster boundaries are emitted, keep their ranges coherent with branch entries.
4. Serialize UserInfo and named objects through their proper attachment points, including any required object-reference context.
5. Finish file-level indexes and metadata. ROOT 6.40 `TFile::Write` writes the directory tree, StreamerInfo, free segments and file header. `WriteStreamerInfo` gathers used class schemas into a list; writable close also invokes it. Merely appending basket bytes does not constitute a finalized interoperable file. [TFile Write, Close and WriteStreamerInfo](https://root.cern.ch/doc/v640/TFile_8cxx_source.html).

**Checkpoint distinction:** ROOT's AutoSave writes a tree-header key; optional FlushBaskets closes current baskets, and SaveSelf updates directory visibility. The cited 6.30 documentation describes recovery to the last AutoSave checkpoint and its write cost. This provides a separate historical mechanism to consider if crash recovery or reading during an unfinished write is desired; neither behavior follows automatically from “incremental writing.” [ROOT 6.30 TTree AutoSave](https://root.cern.ch/doc/v630/classTTree.html).

## Recommended producer-backed fixture checklist

This checklist proposes evidence to collect; it is not a selected acceptance matrix. Every fixture should record exact producer version/build, dictionary/source declarations, branch creation call and requested split level, observed branch/leaf types and names, class-version/StreamerInfo inventory, compression settings, basket/cluster ranges, and expected values. Retain producer scripts and validate outputs with ROOT; use uproot independently where the feature is supported.

- Scalar and fixed-array numeric branches: signed/unsigned boundary values, boolean, finite values and special floating-point values. Include at least one branch with multiple leaves.
- Counted primitive arrays: empty, singleton and large entries, shared counters, additional fixed dimensions, unequal basket boundaries and an entry larger than normal basket target size. Test count-only projection and data projection that requires hidden counters.
- Distinct STL-vector fixtures if selected, rather than treating counted leaves as their substitute. Include reduced-precision types and strings only if admitted by the contract.
- TLorentzVector 4/TVector3 3: standalone named object, unsplit TTree object branch, requested split levels 1 and 99, and collections if selected. Observe actual splitting and do not predeclare `fP.fX` etc. as branch names. Contrast a plainly splittable user class with equivalent logical fields.
- Authentic historical TLorentzVector/TVector3 fixtures for each admitted version. Current ROOT defaults cannot by themselves prove old-write compatibility; source-backed old readers need real old producers or independently validated archived files.
- Metadata: no UserInfo, empty list, heterogeneous supported objects, order/options, nested containers, repeated pointers and null references. Named objects in root/subdirectories and repeated key cycles are distinct cases.
- Feature variation: uncompressed and selected codecs, ordinary offsets and generated-offset I/O features, embedded/resident basket representations, multiple clusters, zero entries and final partial baskets. Unknown critical I/O bits should fail explicitly if unsupported.
- Writer interoperability: reopen finalized output in ROOT, inspect schemas/counts, read every value and metadata object, append several batches until basket-index capacity grows, and check that readers agree after finalization. Test checkpoint/recovery semantics separately only if promised.
- Reference graphs if admitted: aliases and cycles within one serialization context; separately TRef/TRefArray with ProcessID bookkeeping and optional reference branches. File-offset relocation makes opaque byte-copy preservation a question to validate, not an assumed fallback.

## What remains unresolved

This research establishes why the compatibility matrix must name **physical layouts and class versions**, not only logical types. It does not establish exact producer split layouts, select historical ROOT releases, prove universal custom-streamer decoding, inventory every STL/TClonesArray case, or supply correctness/performance measurements. The next compatibility decision can use these facts to select the smallest representative fixture corpus and explicitly defer or reject the remaining families.
