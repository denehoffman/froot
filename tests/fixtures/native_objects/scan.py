"""Inventory explicit class models without importing or running upstream code."""
import argparse
import ast
from collections import defaultdict
from pathlib import Path
import re
import subprocess

SOURCES = {
    "uproot": ("https://github.com/scikit-hep/uproot5/tree/", "946e53fd66d41e8a6aadb99a25ecdebb7808df40", "/src/uproot/models"),
    "UnROOT.jl": ("https://github.com/JuliaHEP/UnROOT.jl/tree/", "66148cffdac6b49b6d5c4daab6a1136383ae01c1", "/src"),
    "groot": ("https://codeberg.org/go-hep/hep/src/commit/", "1802760a08ebba2a64b98f54bda7b0d3cb73752b", "/groot"),
}


def uproot(path):
    root = path / "src/uproot"
    models = defaultdict(set)
    writable = set()
    for f in sorted([*root.glob("models/*.py"), root / "streamers.py"]):
        for cls in ast.parse(f.read_text()).body:
            if not isinstance(cls, ast.ClassDef) or not cls.name.startswith("Model_"):
                continue
            name = cls.name.removeprefix("Model_")
            if name in ("TTree_NumEntries", "TObjArrayOfTBaskets"):
                continue
            if any(ast.unparse(base).endswith("DispatchByVersion") for base in cls.bases):
                continue
            name, _, version = name.partition("_v")
            name = re.sub(r"_([0-9a-f]+)_", lambda m: bytes.fromhex(m[1]).decode(), name)
            models[name].add(int(version) if version else -1)
            if any(isinstance(item, ast.Assign) and ast.unparse(item) == "writable = True"
                   for item in cls.body):
                writable.add(name)
    return {name: versions(v) + (" W" if name in writable else "") for name, v in models.items()}


def unroot(path):
    models = defaultdict(set)
    for f in sorted((path / "src").glob("*.jl")):
        for line in f.read_text().splitlines():
            if line.startswith("#"):
                continue
            match = re.match(
                r'^(?:(?:Base\.@kwdef |@tstreamer_element_struct )?(?:mutable )?'
                r'(?:struct |const )|(?:function )?(?=(?:TH[123]\w|TDirectory|TNtupleD?|TTree)\(io))'
                r'(?:var"([^"]+)"|((?:T|Roo|ROOT_)\w+))', line,
            )
            if not match:
                continue
            raw = (match[1] or match[2]).replace("_3a3a_", "::")
            if raw in ("TKeyNode", "TBasketKey"):
                continue
            name, version = re.fullmatch(r"(.+?)(?:_(\d+))?", raw).groups()
            models[name].add(int(version) if version else -1)
    # TTree is dispatched in one function, unlike TBranch_N.
    if "preamble.version == 5" in (path / "src/bootstrap.jl").read_text():
        models["TTree"].add(5)
    if (path / "src/RNTuple").is_dir() or list((path / "src").glob("*NTuple*")):
        models["ROOT::RNTuple"].add(-1)
    return {name: versions(v) for name, v in models.items()}


def versions(v):
    return ", ".join("model" if x == -1 else str(x) for x in sorted(v))


def groot(path):
    root = path / "groot"
    tags = {name: v for v, name in re.findall(
        r"= (\d+)\s+// ROOT version for (\S+)", (root / "rvers/versions_gen.go").read_text())}
    streamers = dict(re.findall(
        r'NewCxxStreamerInfo\("([^"]+)", (\d+),',
        (root / "rdict/cxx_root_streamers_gen.go").read_text(),
    ))
    for name, version in streamers.items():
        if name in tags and tags[name] != version:
            raise SystemExit(f"{name} has separate groot class and streamer versions")
    factory = set()
    for f in sorted(root.glob("r*/*.go")):
        if not f.name.endswith("_test.go"):
            factory.update(re.findall(r'rtypes\.Factory\.Add\("((?:T|ROOT::)\w+)"', f.read_text()))
    result = {}
    for name in tags.keys() | streamers.keys() | factory:
        flags = ("F" if name in factory else "") + ("D" if name in streamers else "")
        version = tags.get(name, streamers.get(name, "model"))
        result[name] = f"{version} {flags or 'tag'}"
    return result


def coverage():
    result = {}
    def mark(status, names):
        for name in names.split():
            result[name] = status

    mark("key", """
        TNamed TObjString TParameter TObject TDatime TUUID TTime TString TBits
        TArrayC TArrayS TArrayI TArrayL TArrayL64 TArrayF TArrayD
        TList THashList TMap TObjArray TVector2 TVector3 TLorentzVector
        TVectorT<double> TVectorT<float> TMatrixT<double> TMatrixT<float>
        TMatrixTSym<double> TMatrixTSym<float>
        TAtt3D TAttAxis TAttCanvas TAttFill TAttLine TAttMarker TAttPad TAttText
        TBox TText TLatex TFriendElement TFeldmanCousins TConfidenceLevel
        TLimit TLimitDataSource TGraph TGraphErrors TGraphAsymmErrors
        TMultiGraph TScatter TGraphMultiErrors TEfficiency
        TF1 TF1Parameters TF1Convolution TF1NormSum TFormula
        TProfile TProfile2D TProfile3D TCanvas TPad TPaveText TPaveStats
        TTreeIndex TDataSet TTable TTableDescriptor THashTable TH2Poly TH2PolyBin
    """)
    mark("key, stored IDs", "TProcessID TProcessUUID TRef TRefArray TRefTable")
    mark("key, manifest", "TChain")
    mark("key, no external baskets", "TBranchRef")
    mark("collection base metadata", "TCollection TSeqCollection")
    mark("key, fit snapshots", "RooFitResult RooArgList RooRealVar RooUniformBinning")
    mark("base, fit snapshots", """
        RooAbsArg RooAbsBinning RooAbsCollection RooAbsLValue RooAbsReal
        RooAbsRealLValue RooDirItem RooPrintable RooRefArray RooSTLRefCountList<RooAbsArg>
    """)
    for dimension in "123":
        for suffix in "CSILFD":
            mark("key", f"TH{dimension}{suffix}")
    mark("base", "TAttBBox2D TArray TF1AbsComposition TMatrixTBase<double> TMatrixTBase<float>")
    mark("base", "TVirtualPad TVirtualPaveStats TQObject")
    mark("Julia name for TAttBBox2D base", "TAttBox2D")
    mark("base 3 (Geant4), 4–8", "TH1")
    mark("base 3–5", "TH2")
    mark("base 3–6", "TH3")
    mark("base 6 (Geant4), 7–10", "TAxis")
    mark("tree 5, 9, 12, 15–20", "TTree")
    mark("tree 8–13", "TBranch")
    mark("tree 2–3, external and resident", "TBasket")
    mark("tree 1 (Geant4 primitive vectors), 8–10", "TBranchElement")
    mark("tree, preserves class on skim", "TNtuple TNtupleD")
    mark("tree", """
        ROOT::TIOFeatures TBranchObject TLeaf TLeafObject TLeafElement
        TLeafO TLeafB TLeafS TLeafI TLeafL TLeafC TLeafF TLeafD
    """)
    mark("tree reader, ordinary primitive output", "TLeafG TLeafD32 TLeafF16")
    mark("key, selected element classes", "TClonesArray")
    mark("selected layouts", "ROOT::RNTuple")
    mark("container", "TFile TKey TDirectory TDirectoryFile TFree")
    mark("catalog", """
        TStreamerInfo TStreamerElement TStreamerBase TStreamerBasicType TStreamerBasicPointer
        TStreamerObject TStreamerObjectAny TStreamerObjectPointer TStreamerString TStreamerSTL
    """)
    mark("catalog", "TStreamerLoop")
    mark("catalog reader", "TStreamerArtificial TStreamerSTLstring TStreamerObjectAnyPointer")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("uproot", "unroot", "groot"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    links = []
    for (project, (url, revision, sub)), path in zip(SOURCES.items(), vars(args).values()):
        head = subprocess.check_output(["git", "-C", path, "rev-parse", "HEAD"], text=True).strip()
        if head != revision:
            raise SystemExit(f"expected {project} {revision}, found {head}")
        links.append(f"[{project} `{revision[:9]}`]({url}{revision}{sub})")

    scans = [uproot(args.uproot), unroot(args.unroot), groot(args.groot)]
    status = coverage()
    names = sorted(set().union(*scans))
    print("# Explicit ROOT object models\n")
    print(f"Source snapshot of {len(names)} names across {', '.join(links)}.\n")
    print("""Reproduce with [scan.py](../../tests/fixtures/native_objects/scan.py) and clean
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
| --- | --- | --- | --- | --- |""")
    for name in names:
        cells = [f"`{name}`", *(scan.get(name, "—") for scan in scans), status.get(name, "open")]
        print("| " + " | ".join(cells) + " |")


if __name__ == "__main__":
    main()
