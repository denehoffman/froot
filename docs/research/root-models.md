# Explicit ROOT object models

Source snapshot of 162 names across [uproot `946e53fd6`](https://github.com/scikit-hep/uproot5/tree/946e53fd66d41e8a6aadb99a25ecdebb7808df40/src/uproot/models), [UnROOT.jl `66148cffd`](https://github.com/JuliaHEP/UnROOT.jl/tree/66148cffdac6b49b6d5c4daab6a1136383ae01c1/src), [groot `1802760a0`](https://codeberg.org/go-hep/hep/src/commit/1802760a08ebba2a64b98f54bda7b0d3cb73752b/groot).

Reproduce with [scan.py](../../tests/fixtures/native_objects/scan.py) and clean
checkouts in that order. The script reads model declarations, including uproot
streamers, Julia constructors, Go version constants, generated C++ streamer
declarations and factory registration literals. It excludes generated user
dictionaries. It cannot infer every branch inside a custom streamer or every
spelling resolved at runtime.

Numbers are class tags declared by the project. `model` means the scanned name
has no numeric suffix. `W` marks an explicit uproot `writable = True` assignment.
`F` marks a literal Go factory entry and `D` a dictionary in groot's
`cxx_root_streamers_gen.go`. A Go `tag` alone only records a version constant.
These signals do not guarantee serialization in either direction.

The froot column is a maintained assessment. `key` means typed key read and
write for supported layouts. `base` means embedded in another type. `tree`,
`container` and `catalog` describe internal roles. A catalog entry exposes
metadata without implying a decoder for the data it describes. `open` identifies
a gap or an unassessed helper. See [typed objects](../book/reference/objects.md)
and [ROOT verification](../../tests/fixtures/native_objects/README.md) for
version limits, test cases and exclusions.

Each row describes a class or helper. A file can combine many classes and
storage modes. `TTree` discovery can succeed for branches with unsupported
storage. Skims preserve `TNtuple` and `TNtupleD` wrappers but omit aliases,
friends and secondary indexes. The STAR reader accepts table subclasses inside
the `StIOEvent` envelope. RooFit support covers real-valued snapshots with uniform binning. ROOT execution,
arbitrary C++ dictionaries and process-wide object identity are outside those
profiles. `TChain` support covers file and branch manifests without opening
the named files. `TBranchRef` covers standalone metadata without disk baskets.
The [histogram fixtures](../../tests/fixtures/histogram/README.md) include
early dictionaries with nonrecursive checksums. [Tree fixtures](../../tests/fixtures/ttree_resident/README.md)
cover resident baskets and autosaves with both external and resident data.
Generated offsets, displacement tables and arbitrary split objects remain
outside these tests.

| Class | uproot | UnROOT.jl | groot | froot |
| --- | --- | --- | --- | --- |
| `ROOT::RNTuple` | model | model | — | selected layouts |
| `ROOT::TIOFeatures` | model | model | 1 D | tree |
| `RooAbsArg` | — | model | — | base, fit snapshots |
| `RooAbsBinning` | — | model | — | base, fit snapshots |
| `RooAbsCollection` | — | model | — | base, fit snapshots |
| `RooAbsLValue` | — | model | — | base, fit snapshots |
| `RooAbsReal` | — | model | — | base, fit snapshots |
| `RooAbsRealLValue` | — | model | — | base, fit snapshots |
| `RooArgList` | — | model | — | key, fit snapshots |
| `RooDirItem` | — | model | — | base, fit snapshots |
| `RooFitResult` | — | model | — | key, fit snapshots |
| `RooPrintable` | — | model | — | base, fit snapshots |
| `RooRealVar` | — | model | — | key, fit snapshots |
| `RooRefArray` | — | model | — | base, fit snapshots |
| `RooSTLRefCountList<RooAbsArg>` | — | model | — | base, fit snapshots |
| `RooUniformBinning` | — | model | — | key, fit snapshots |
| `TArray` | model W | — | 1 D | base |
| `TArrayC` | model | — | 1 FD | key |
| `TArrayD` | model | model | 1 FD | key |
| `TArrayF` | model | model | 1 FD | key |
| `TArrayI` | model | model | 1 FD | key |
| `TArrayL` | model | — | 1 FD | key |
| `TArrayL64` | model | — | 1 FD | key |
| `TArrayS` | model | — | 1 FD | key |
| `TAtt3D` | 1 W | — | — | key |
| `TAttAxis` | 4 W | 4 | 4 FD | key |
| `TAttBBox2D` | — | — | 0 FD | base |
| `TAttBox2D` | — | 0 | — | Julia name for TAttBBox2D base |
| `TAttCanvas` | — | — | 1 FD | key |
| `TAttFill` | 1, 2 W | 1, 2 | 2 FD | key |
| `TAttLine` | 1, 2 W | 1, 2 | 2 FD | key |
| `TAttMarker` | 2 W | 1, 2, 3 | 3 FD | key |
| `TAttPad` | — | — | 4 FD | key |
| `TAttText` | — | 2 | — | key |
| `TAxis` | 10 W | 6, 7, 8, 9, 10 | 10 FD | base 6 (Geant4), 7–10 |
| `TBasket` | model | — | 3 FD | tree 2–3, external and resident |
| `TBits` | — | — | 1 D | key |
| `TBox` | — | — | 3 FD | key |
| `TBranch` | 10, 11, 12, 13 | 8, 12, 13 | 13 FD | tree 8–13 |
| `TBranchElement` | 8, 9, 10 | 9, 10 | 10 FD | tree 1 (Geant4 primitive vectors), 8–10 |
| `TBranchObject` | 1 | — | 1 FD | tree |
| `TBranchRef` | — | — | 1 D | key, no external baskets |
| `TCanvas` | — | — | 8 FD | key |
| `TChain` | — | — | 5 D | key, manifest |
| `TClonesArray` | model | — | 4 FD | key, selected element classes |
| `TCollection` | — | — | 3 D | collection base metadata |
| `TConfidenceLevel` | — | — | 1 FD | key |
| `TDataSet` | model | — | — | key |
| `TDatime` | model | — | 1 FD | key |
| `TDirectory` | — | model | 5 FD | container |
| `TDirectoryFile` | — | — | 5 FD | container |
| `TEfficiency` | 2 W | — | 2 FD | key |
| `TF1` | — | — | 12 FD | key |
| `TF1AbsComposition` | — | — | 1 FD | base |
| `TF1Convolution` | — | — | 1 FD | key |
| `TF1NormSum` | — | — | 1 FD | key |
| `TF1Parameters` | — | — | 1 FD | key |
| `TFeldmanCousins` | — | — | 1 FD | key |
| `TFile` | — | — | 8 D | container |
| `TFormula` | — | — | 14 FD | key |
| `TFree` | — | — | model F | container |
| `TFriendElement` | — | 2 | — | key |
| `TGraph` | 4 W | — | 5 FD | key |
| `TGraphAsymmErrors` | 3 W | — | 3 FD | key |
| `TGraphErrors` | 3 W | — | 3 FD | key |
| `TGraphMultiErrors` | — | — | 1 FD | key |
| `TH1` | 8 W | 3, 4, 5, 6, 7, 8 | 8 FD | base 3 (Geant4), 4–8 |
| `TH1C` | 3 W | — | 3 D | key |
| `TH1D` | 3 W | model | 3 FD | key |
| `TH1F` | 3 W | model | 3 FD | key |
| `TH1I` | 3 W | model | 3 FD | key |
| `TH1L` | 0 W | — | — | key |
| `TH1S` | 3 W | — | 3 D | key |
| `TH2` | 5 W | 3, 4, 5 | 5 FD | base 3–5 |
| `TH2C` | 4 W | — | 4 D | key |
| `TH2D` | 4 W | model | 4 FD | key |
| `TH2F` | 4 W | model | 4 FD | key |
| `TH2I` | 4 W | model | 4 FD | key |
| `TH2L` | 0 W | — | — | key |
| `TH2Poly` | — | — | 3 D | key |
| `TH2PolyBin` | — | — | 1 D | key |
| `TH2S` | 4 W | — | 4 D | key |
| `TH3` | 6 W | 3, 4, 5, 6 | — | base 3–6 |
| `TH3C` | 4 W | — | — | key |
| `TH3D` | 4 W | model | — | key |
| `TH3F` | 4 W | model | — | key |
| `TH3I` | 4 W | model | — | key |
| `TH3L` | 0 W | — | — | key |
| `TH3S` | 4 W | — | — | key |
| `THashList` | model W | model | 0 FD | key |
| `THashTable` | — | — | 0 D | key |
| `TKey` | — | model | 4 FD | container |
| `TLatex` | — | 2 | — | key |
| `TLeaf` | 2 | model | 2 FD | tree |
| `TLeafB` | 1 | model | 1 FD | tree |
| `TLeafC` | 1 | model | 1 FD | tree |
| `TLeafD` | 1 | model | 1 FD | tree |
| `TLeafD32` | 1 | model | 2 FD | tree reader, ordinary primitive output |
| `TLeafElement` | 1 | model | 1 FD | tree |
| `TLeafF` | 1 | model | 1 FD | tree |
| `TLeafF16` | 1 | model | 2 FD | tree reader, ordinary primitive output |
| `TLeafG` | 1 | model | 1 FD | tree reader, ordinary primitive output |
| `TLeafI` | 1 | model | 1 FD | tree |
| `TLeafL` | 1 | model | 1 FD | tree |
| `TLeafO` | 1 | model | 1 FD | tree |
| `TLeafObject` | — | — | 4 FD | tree |
| `TLeafS` | 1 | model | 1 FD | tree |
| `TLimit` | — | — | 2 FD | key |
| `TLimitDataSource` | — | — | 2 FD | key |
| `TList` | model W | model | 5 FD | key |
| `TLorentzVector` | — | — | 4 FD | key |
| `TMap` | — | — | 3 FD | key |
| `TMatrixTBase<double>` | — | model | — | base |
| `TMatrixTSym<double>` | 5 | model | — | key |
| `TMultiGraph` | — | — | 2 FD | key |
| `TNamed` | model W | 1 | 1 FD | key |
| `TNtuple` | — | model | 2 FD | tree, preserves class on skim |
| `TNtupleD` | — | model | 1 FD | tree, preserves class on skim |
| `TObjArray` | model W | model | 3 FD | key |
| `TObjString` | model W | model | 1 FD | key |
| `TObject` | model W | model | 1 FD | key |
| `TPad` | — | — | 13 FD | key |
| `TPaveStats` | — | 5 | — | key |
| `TPaveText` | — | 2 | — | key |
| `TProcessID` | — | — | 1 FD | key, stored IDs |
| `TProcessUUID` | — | — | 1 D | key, stored IDs |
| `TProfile` | 7 W | — | 7 FD | key |
| `TProfile2D` | 8 W | — | 8 FD | key |
| `TProfile3D` | 8 W | — | — | key |
| `TQObject` | — | — | 1 FD | base |
| `TRef` | model | — | 1 FD | key, stored IDs |
| `TRefArray` | model | — | 1 FD | key, stored IDs |
| `TRefTable` | — | — | 3 FD | key, stored IDs |
| `TScatter` | — | — | 2 FD | key |
| `TSeqCollection` | — | — | 0 D | collection base metadata |
| `TStreamerArtificial` | model | model | 0 FD | catalog reader |
| `TStreamerBase` | model | model | 3 FD | catalog |
| `TStreamerBasicPointer` | model | model | 2 FD | catalog |
| `TStreamerBasicType` | model | model | 2 FD | catalog |
| `TStreamerElement` | model W | model | 4 FD | catalog |
| `TStreamerInfo` | model W | model | 10 FD | catalog |
| `TStreamerLoop` | model | model | 2 FD | catalog |
| `TStreamerObject` | model | model | 2 FD | catalog |
| `TStreamerObjectAny` | model | model | 2 FD | catalog |
| `TStreamerObjectAnyPointer` | model | model | 1 FD | catalog reader |
| `TStreamerObjectPointer` | model | model | 2 FD | catalog |
| `TStreamerSTL` | model | model | 3 FD | catalog |
| `TStreamerSTLstring` | model | model | 2 FD | catalog reader |
| `TStreamerString` | model | model | 2 FD | catalog |
| `TString` | model W | model | 2 D | key |
| `TTable` | 4 | — | — | key |
| `TTableDescriptor` | 4 | — | — | key |
| `TText` | — | 3 | — | key |
| `TTime` | 2 | — | — | key |
| `TTree` | 16, 17, 18, 19, 20 | model, 5 | 20 FD | tree 5, 9, 12, 15–20 |
| `TTreeIndex` | — | 1, 2 | — | key |
| `TUUID` | — | — | 1 FD | key |
| `TVector2` | — | — | 3 FD | key |
| `TVector3` | — | — | 3 FD | key |
| `TVectorT<double>` | — | model | — | key |
| `TVirtualPad` | — | — | 3 FD | base |
| `TVirtualPaveStats` | — | 0 | — | base |
