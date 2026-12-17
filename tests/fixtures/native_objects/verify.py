"""Regenerate or independently check native ROOT object fixtures and declarations."""
import argparse
import hashlib
import os
from pathlib import Path
import shlex
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
OBJECTS = HERE / "native.root"
TREES = HERE / "trees.root"
DECLARATIONS = ROOT / "src/objects/native/dictionaries.rs"
STAR = DECLARATIONS.with_name("star_dictionaries.rs")
HASHES = HERE / "sha256.txt"
CLASSES = (
    "TVirtualIndex",
    "TChain",
    "TBranchRef",
    "TTime",
    "TUUID",
    "TBits",
    "TVector2",
    "TMatrixT<double>",
    "TMatrixTBase<double>",
    "TVectorT<double>",
    "TMatrixT<float>",
    "TMatrixTBase<float>",
    "TVectorT<float>",
    "TAttAxis",
    "TAttPad",
    "TAttCanvas",
    "TAttText",
    "TAtt3D",
    "TBox",
    "TAttBBox2D",
    "TFeldmanCousins",
    "TFriendElement",
    "TText",
    "TLatex",
    "TEfficiency",
    "TMultiGraph",
    "TScatter",
    "TGraphMultiErrors",
    "TConfidenceLevel",
    "TLimit",
    "TLimitDataSource",
    "TFormula",
    "TF1",
    "TF1Parameters",
    "TF1AbsComposition",
    "TF1Convolution",
    "TF1NormSum",
    "TColor",
    "TPad",
    "TVirtualPad",
    "TPaveText",
    "TPave",
    "TPaveStats",
    "TVirtualPaveStats",
    "TRefTable",
    "TProcessID",
    "TProcessUUID",
    "TH2Poly",
    "TH2PolyBin",
    "TExec",
    "RooFitResult",
    "RooPrintable",
    "RooDirItem",
    "RooArgList",
    "RooAbsCollection",
    "RooAbsRealLValue",
    "RooAbsReal",
    "RooAbsArg",
    "RooAbsLValue",
    "RooSTLRefCountList<RooAbsArg>",
    "RooUniformBinning",
    "RooRealVarSharedProperties",
    "RooSharedProperties",
)


def digest():
    return "".join(
        f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.relative_to(ROOT).as_posix()}\n"
        for p in (OBJECTS, TREES, DECLARATIONS, STAR)
    )


def config(flag):
    return subprocess.check_output(["root-config", flag], text=True).strip()


def compile_tool(source, tmp):
    exe = tmp / source.stem
    subprocess.run(
        [os.environ.get("CXX", "c++"), *shlex.split(config("--cflags")), source,
         "-o", exe, *shlex.split(config("--libs")), "-lRooFitCore"], check=True,
    )
    return exe


def export(exporter, tmp, source, names, destination, generate):
    table = tmp / destination.name
    subprocess.run([exporter, source, table, ",".join(names)], check=True)
    text = table.read_text().replace("super::metadata::", "crate::objects::declaration::")
    if destination == STAR:
        text = text.replace("Class declarations from pinned ROOT 6.40.04;",
                            "STAR declarations from uproot-issue-418.root;")
        text = text.replace("{Class, Element, Counter}", "{Class, Element}")
    for name in names:
        if f'Class {{ name:b"{name}"' not in text:
            raise SystemExit(f"missing declaration for {name}")
    table.write_text(text)
    subprocess.run(["rustfmt", "--edition", "2024", table], check=True)
    if generate:
        destination.write_bytes(table.read_bytes())
    elif table.read_bytes() != destination.read_bytes():
        raise SystemExit(f"ROOT declarations differ from {destination}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--generate", action="store_true")
    mode.add_argument("--verify", action="store_true")
    mode.add_argument("--check", action="store_true")
    parser.add_argument("--star", type=Path, help="also export STAR declarations from uproot-issue-418.root")
    args = parser.parse_args()
    if not args.generate and digest() != HASHES.read_text():
        raise SystemExit("native object fixture or dictionary hash changed")
    if args.check:
        print("Checked object and tree fixtures and declarations without ROOT")
        return
    if config("--version") != "6.40.04":
        raise SystemExit("Use ROOT 6.40.04 to reproduce these fixtures")
    with tempfile.TemporaryDirectory(prefix="froot-native-") as directory:
        tmp = Path(directory)
        oracle = compile_tool(HERE / "objects.cxx", tmp)
        exporter = compile_tool(HERE.parent / "ttree_write/metadata.cxx", tmp)
        if args.generate:
            subprocess.run([oracle, OBJECTS], check=True)
            subprocess.run([oracle, "--trees", TREES], check=True)
        export(exporter, tmp, OBJECTS, CLASSES, DECLARATIONS, args.generate)
        if args.star:
            if hashlib.sha256(args.star.read_bytes()).hexdigest() != (
                "5a1ca97459117ccda57ddf69381f379a53fce9674328273a863a3a50ad3db4d2"
            ):
                raise SystemExit("expected the pinned uproot-issue-418.root")
            export(exporter, tmp, args.star, ("TDataSet", "StEvtHddr"), STAR, args.generate)
        if args.generate:
            HASHES.write_text(digest())
        output = tmp / "copy.root"
        tuples = tmp / "tuples.root"
        subprocess.run(
            ["cargo", "test", "--locked", "--test", "native_objects"],
            cwd=ROOT, env={**os.environ, "FROOT_NATIVE_OUTPUT": str(output),
                           "FROOT_TUPLE_OUTPUT": str(tuples)}, check=True,
        )
        subprocess.run([oracle, "--check-tuples", tuples], check=True)
        print("ROOT verified TNtuple and TNtupleD skims and memberwise vector arrays")

        def snapshot(path, folder):
            folder.mkdir()
            subprocess.run([oracle, path, folder], check=True)
            values = {}
            for entry in folder.iterdir():
                key, data = entry.read_bytes().split(b"\n", 1)
                if key in values:
                    raise SystemExit(f"duplicate test key {key!r}")
                values[key] = data
            return values

        original = snapshot(OBJECTS, tmp / "source")
        copied = snapshot(output, tmp / "output")
        if original.keys() != copied.keys():
            raise SystemExit(f"different key sets {original.keys() ^ copied.keys()}")
        for key, value in original.items():
            if value != copied[key]:
                raise SystemExit(f"ROOT reserialization differs for {key!r}")
        print(f"ROOT compared {len(copied)} keys")


if __name__ == "__main__":
    main()
