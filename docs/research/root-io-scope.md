# ROOT I/O scope: storage, streamers, and user metadata

Research date: 2026-10-11. This note supports the initial froot Wayfinder discussion. It records facts and open questions; it does not settle release scope or architecture. Sources are official ROOT documentation/source and uproot documentation. ROOT `master` pages can change; the RNTuple format source below is the versioned ROOT 6.40 specification.

## RDataFrame is an interface; TTree and RNTuple are storage targets

**Established:** RDataFrame is ROOT's high-level analysis interface over data sources. Its `Snapshot` action writes selected columns to a TTree or RNTuple in a ROOT file. Therefore “files written using RDataFrame” does not identify a third event-storage format. [ROOT RDataFrame reference](https://root.cern.ch/doc/master/classROOT_1_1RDataFrame.html).

**Established:** RNTuple has its own binary format: pages and metadata envelopes, embedded in a ROOT file through an RNTuple anchor and non-indexed RBlob keys. Its payload type encoding differs from regular ROOT serialization. [ROOT 6.40 RNTuple binary format specification, introduction and ROOT-file embedding](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

**Inference for froot:** clarify whether “modern storage” means RNTuple, then treat TTree and RNTuple as separate compatibility workstreams. Supporting their stored data does not require reproducing RDataFrame's query-processing interface. Their public Rust interfaces might share concepts, but shared concepts do not imply identical disk codecs.

## TTree terms for the design discussion

**Source-backed definitions:** an entry is one logical row. A branch is a column; its buffers hold values from multiple entries. A basket is a buffered storage block for one branch's entry data. Baskets from different branches need not cover identical entry ranges. A cluster groups baskets covering a common entry range. [ROOT trees manual, entries, branches, baskets, and clusters](https://root.cern.ch/manual/trees/#the-tree-and-its-data), [TBasket reference](https://root.cern.ch/doc/master/classTBasket.html).

**Design distinction:** an application batch is an API processing unit. Whether it aligns with baskets or clusters is an open design choice, not part of the entry definition. An entry may represent a physics event in the user's dataset; ROOT itself does not require that interpretation.

## Metadata-driven streamers have a boundary

**Established:** `TStreamerInfo` records members, bases, and their types for class versions. ROOT uses this information for schema evolution and can read some classes without the original dictionary/library. Custom streamers can instead contain handwritten code, including version-specific reading logic. The current manual says custom-streamer schema evolution requires manually maintaining the streamer. [ROOT I/O concepts, class-layout storage and custom streamers](https://root.cern.ch/manual/io/).

**Established:** ROOT explicitly documents that a custom streamer can choose not to use StreamerInfo for decomposition. It also identifies internal classes whose StreamerInfo may exist without matching the bytes actually written. This source contains historical format details; only this narrow distinction is relied on here. [ROOT file layout, StreamerInfo section](https://root.cern.ch/doc/master/rootio.html).

**Established comparison:** uproot supports predefined class models, file-specific custom classes, and generated classes from StreamerInfo. It explicitly does not execute schema-evolution rules expressed as C++ code. Its documented TLorentzVector example describes version 4 as `TObject`, `fP: TVector3`, and `fE: double`, with TVector3 version 3 holding `fX`, `fY`, and `fZ`. [uproot ReadOnlyFile reference](https://uproot.readthedocs.io/en/stable/uproot.reading.ReadOnlyFile.html).

**Inference for froot:** automatic support can target metadata-described serialization. Arbitrary C++ streamer programs cannot generally be reconstructed from class-member metadata alone. Pure Rust support for such formats requires corresponding Rust codecs (or another explicitly chosen mechanism), and their executable post-read behavior is a separate concern. An extensible codec mechanism is consistent with broad compatibility; a promise of universal automatic decoding from any ROOT file is not justified by these sources. This applies to writing as well: member descriptions alone do not specify arbitrary custom output logic.

## User metadata has distinct attachment points

**Established:** `TTree::GetUserInfo()` returns the list of user objects associated with that tree. It creates the list if absent, and the tree owns/deletes its entries by default. This is a TList of objects, not merely string key/value metadata. [TTree GetUserInfo reference](https://root.cern.ch/doc/master/classTTree.html).

**Established:** the checked TFile API exposes object retrieval/writing through its directory interface. Neither the checked API reference nor header contains `GetUserInfo`. This is an API inventory finding, not proof about every downstream file convention. File-level user data can be stored as named objects in directories. [ROOT 6.40 TFile reference](https://root.cern.ch/doc/v640/classTFile.html), [TFile header](https://root.cern.ch/doc/master/TFile_8h_source.html).

**Established:** the ROOT 6.40 RNTuple format has linked attribute sets for user-defined metadata. Each is another RNTuple linked from the main footer; restrictions include prohibiting ROOT-streamer-object fields in an attribute set. This is distinct from TTree's UserInfo TList. [RNTuple specification, linked attribute sets](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

**Inference for froot:** preserve the distinction between tree UserInfo, RNTuple attributes, and ordinary directory objects used as file metadata. Ask for a representative user file or producer convention before designing a universal “file UserInfo” API.

## TLorentzVector is a useful version-compatibility example

**Established:** current ROOT's TLorentzVector streamer dispatches versions greater than 3 to `ReadClassBuffer` and writes through `WriteClassBuffer`. Its older-version path reads x/y/z directly, assigns them to fP, then reads fE; the TObject portion is omitted for version 2. Thus the same logical four-vector has materially different historical read paths. [TLorentzVector source, Streamer at source lines 298–320](https://root.cern.ch/doc/master/TLorentzVector_8cxx_source.html).

**Established:** TVector3 similarly uses `ReadClassBuffer` for versions greater than 2 and handwritten older-version reading; its old path includes TObject only for versions less than 2 before reading fX/fY/fZ. A TLorentzVector codec therefore needs to account for nested class version behavior, not only the outer version. [TVector3 source, Streamer at source line 418](https://root.cern.ch/doc/master/TVector3_8cxx_source.html).

**Established general tree layout:** split level 0 stores an object's members together in one branch. Splitting creates subbranches for members/bases and can recurse into classes and collections. Actual splitting depends on dictionary rules and split capability. [ROOT trees manual, class branches and splitting](https://root.cern.ch/manual/trees/).

**Conditional layout illustration:** for a split representation of the documented version-4 member structure, the component paths conceptually follow `fP.fX`, `fP.fY`, `fP.fZ`, and `fE`; an unsplit branch instead requires interpreting the serialized object stream. These are logical paths, not asserted exact branch names. This investigation did not generate or inspect a ROOT fixture, and does not establish whether a particular ROOT release splits TLorentzVector/TVector3 at each requested level. The manual's custom-streamer splitting restrictions make a producer-backed fixture important before claiming this exact physical layout.

**Inference for froot:** distinguish logical values, file class identity/version, and physical branch layout. A high-performance batch view need not recreate ROOT's C++ class hierarchy, but it must respect the layout actually present.

## Questions the design map should settle

1. Which TTree and RNTuple features and producer versions define the first compatibility target?
2. Does support mean metadata-driven dynamic inspection, typed Rust materialization, opaque preservation, custom Rust codecs, or several of these?
3. What happens for unknown custom streamers and C++ schema rules: explicit unsupported error, opaque access/copying, or supplied adapters?
4. Which UserInfo contents and file-metadata conventions must round-trip?
5. Which TLorentzVector, nested vectors/collections, and split/unsplit fixtures form the acceptance corpus?
6. How should RNTuple attributes and ROOT-streamer fields enter the roadmap?

No fixtures or performance measurements were produced by this research. No architecture, traits, release scope, or universal-support promise has been selected.
