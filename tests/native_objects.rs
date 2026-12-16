#![cfg(any(unix, windows))]

use froot::*;
use std::path::PathBuf;

const SOURCE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/native_objects/native.root"
);

fn temporary(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("froot-native-{}-{name}.root", std::process::id()))
}

#[test]
fn copy_native_objects() -> Result<(), Box<dyn std::error::Error>> {
    let file = froot::open(SOURCE)?;
    let requested = std::env::var_os("FROOT_NATIVE_OUTPUT");
    let path = requested
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| temporary("copy"));
    let mut out = froot::create(&path)?;
    macro_rules! copy {
        ($($ty:ident $(=> $key:literal)?),+ $(,)?) => { $({
            let name = copy!(@key $ty $($key)?);
            let obj = file.object::<$ty>(name).unwrap_or_else(|e| panic!("read {name}: {e}"));
            out.write_object(name, &obj).unwrap_or_else(|e| panic!("write {name}: {e}"));
        })+ };
        (@key $ty:ident $key:literal) => { $key };
        (@key $ty:ident) => { stringify!($ty) };
    }
    copy!(
        TClonesArray => "clones", TClonesArray => "columns", TClonesArray => "momenta",
        TArrayC, TArrayS, TArrayI, TArrayL, TArrayL64, TArrayF, TArrayD, TArrayL64 => "wide",
        TString, TDatime, TTime, TUUID, TObject, TBits, TVector2, TVector3, TLorentzVector,
        TMatrixD => "TMatrixT<double>", TMatrixDSym => "TMatrixTSym<double>", TVectorD => "TVectorT<double>",
        TMatrixF => "TMatrixT<float>", TMatrixFSym => "TMatrixTSym<float>", TVectorF => "TVectorT<float>",
        TAttLine, TAttFill, TAttMarker, TAttAxis, TAttPad, TAttCanvas, TAttText, TAtt3D,
        TBox, TFeldmanCousins, TFriendElement, TText, TLatex, TList, THashList, TObjArray, TMap,
        TMultiGraph, TGraphMultiErrors, TEfficiency, TConfidenceLevel, TScatter, TH1D => "box-hist", TLimit, TLimitDataSource, TF1, TFormula, TF1Parameters, TF1Convolution, TF1NormSum,
        RooRealVar, RooArgList, RooUniformBinning, RooFitResult, TChain, TBranchRef, TTreeIndex, THashTable, TProcessUUID, TH2PolyBin, TH2Poly, TCanvas, TExec, TPad, TPaveText, TPaveStats, TRefTable, TRefArray, TRef, TProcessID => "ProcessID0",
    );
    out.finish()?;
    for path in [std::path::Path::new(SOURCE), &path] {
        let f = froot::open(path)?;
        assert_eq!(
            f.object::<TArrayL64>("wide")?.as_slice(),
            &[9_007_199_254_740_993]
        );
        assert_eq!(
            f.object::<TArrayD>("TArrayD")?.as_slice(),
            &[-17., 2., 100.]
        );
        assert_eq!(f.object::<TString>("TString")?.as_bytes(), b"a\0b");
        assert_eq!(
            f.object::<TDatime>("TDatime")?.components(),
            (2024, 4, 17, 12, 34, 56)
        );
        assert_eq!(f.object::<TTime>("TTime")?.0, -9_007_199_254_740_993);
        assert_eq!(
            f.object::<TUUID>("TUUID")?.0,
            std::array::from_fn(|i| i as u8 + 1)
        );
        assert_eq!(f.object::<TObject>("TObject")?.unique_id, 111);
        let bits = f.object::<TBits>("TBits")?;
        assert_eq!(bits.len(), 19);
        for i in 0..19 {
            assert_eq!(bits.get(i), Some(matches!(i, 0 | 7 | 8 | 18)));
        }
        assert_eq!(bits.get(19), None);
        assert_eq!(f.object::<TVector2>("TVector2")?, TVector2::new(-1.25, 2.5));
        assert_eq!(f.record("TVector2")?.get::<f64>("fX")?, -1.25);
        assert_eq!(
            f.object::<TLorentzVector>("TLorentzVector")?,
            TLorentzVector::new(4., 5., 6., 7.)
        );
        let m = f.object::<TMatrixD>("TMatrixT<double>")?;
        assert_eq!(m.shape(), [2, 3]);
        assert_eq!(m.lower_bounds, [-2, 4]);
        assert_eq!(m.values(), &[-16., -15., -14., -6., -5., -4.]);
        let sym = f.object::<TMatrixFSym>("TMatrixTSym<float>")?;
        assert_eq!(sym.values(), &[11., 12., 13., 22., 23., 33.]);
        assert_eq!(sym.get(2, 0), Some(&13.));
        assert_eq!(sym.get(3, 0), None);
        let v = f.object::<TVectorD>("TVectorT<double>")?;
        assert_eq!(v.lower_bound, -2);
        assert!(v.values()[0].is_sign_negative());
        assert_eq!(f.object::<TAttLine>("TAttLine")?.color, 6);
        assert_eq!(f.object::<TBox>("TBox")?.x1, -1.);
        assert_eq!(f.object::<TLatex>("TLatex")?.text.text(), b"#alpha");
        assert_eq!(
            f.object::<TFeldmanCousins>("TFeldmanCousins")?
                .confidence_level,
            0.975
        );
        let fit = f.object::<TF1>("TF1")?;
        let formula = fit.formula().unwrap();
        assert_eq!(formula.expression(), b"[a]+[b]*x");
        assert_eq!(formula.parameters(), [1.5, -0.75]);
        assert_eq!(
            formula.parameter_indices().collect::<Vec<_>>(),
            [(b"a".as_slice(), 0), (b"b".as_slice(), 1)]
        );
        assert_eq!(
            f.object::<TF1Convolution>("TF1Convolution")?
                .first()
                .unwrap()
                .name(),
            b"f1"
        );
        assert_eq!(
            f.object::<TF1NormSum>("TF1NormSum")?.coefficients(),
            [1., 2.]
        );
        let fit = f.object::<RooFitResult>("RooFitResult")?;
        assert_eq!(fit.min_nll, 4.25);
        assert_eq!(fit.covariance_matrix().unwrap().values(), &[0.0009]);
        let mass = fit.final_parameters().unwrap().get("m").unwrap();
        assert_eq!(mass.value(), 1.25);
        assert_eq!(mass.error, 0.03);
        assert_eq!(mass.unit(), b"GeV");
        assert_eq!(mass.binning().unwrap().bins, 100);
        assert_eq!(
            mass.string_attributes().next().unwrap(),
            (b"data".as_slice(), b"sample".as_slice())
        );
        assert_eq!(
            fit.status_history().collect::<Vec<_>>(),
            [(b"MIGRAD".as_slice(), 1), (b"HESSE".as_slice(), 0)]
        );
        let chain = f.object::<TChain>("TChain")?;
        assert_eq!(chain.name(), b"events");
        assert_eq!(
            chain.files().map(TChainElement::title).collect::<Vec<_>>(),
            [b"one.root", b"two.root"]
        );
        assert_eq!(chain.offsets(), [0, 12, 19]);
        assert!(f.object::<TBranchRef>("TBranchRef")?.table().is_none());
        let ids = f.object::<TProcessUUID>("TProcessUUID")?;
        assert_eq!(ids.uuids().unwrap().len(), 1);
        assert_eq!(ids.active().unwrap().get(0), Some(true));
        let table = f.object::<THashTable>("THashTable")?;
        assert_eq!(
            table
                .entries()
                .next()
                .unwrap()
                .unwrap()
                .string_bytes()
                .unwrap(),
            b"lookup"
        );
        let poly = f.object::<TH2Poly>("TH2Poly")?;
        assert_eq!(poly.name(), b"detector");
        assert_eq!(
            poly.bins().map(|b| b.content).collect::<Vec<_>>(),
            [2.5, 4.]
        );
        assert_eq!(poly.overflow().iter().sum::<f64>(), 1.25);
        let index = f.object::<TTreeIndex>("TTreeIndex")?;
        assert_eq!(index.major_name(), b"run");
        assert_eq!(index.minor_name(), b"entry");
        assert_eq!(index.major_values(), &[0, 0, 1, 1]);
        assert_eq!(index.minor_values().unwrap(), &[0, 2, 1, 3]);
        assert_eq!(index.entry_numbers(), &[3, 1, 2, 0]);
        let canvas = f.object::<TCanvas>("TCanvas")?;
        assert_eq!(canvas.pad.name.as_bytes(), b"run_display");
        assert!(
            matches!(canvas.pad.primitives.entries().next(), Some((Some(CollectionValue::TPad(pad)),_)) if pad.name.as_bytes()==b"inset")
        );
        let note = f.object::<TPaveText>("TPaveText")?;
        assert!(
            matches!(note.lines().unwrap().entries().next(),Some((Some(CollectionValue::TLatex(text)),_)) if text.text.text()==b"message")
        );
        let scatter = f.object::<TScatter>("TScatter")?;
        assert_eq!(scatter.colors().unwrap(), [0.2, 0.3, 0.4]);
        assert_eq!(scatter.graph().unwrap().y(), [2., 5., 4.]);
        let efficiency = f.object::<TEfficiency>("TEfficiency")?;
        assert_eq!(efficiency.beta_bin_parameters()[1], [2.5, 3.5]);
        let Some(CollectionValue::TH1D(passed)) = efficiency.passed() else {
            panic!()
        };
        let Some(CollectionValue::TH1D(total)) = efficiency.total() else {
            panic!()
        };
        assert_eq!(passed.bins(), [1., 1., 0.]);
        assert_eq!(total.bins(), [2., 1., 0.]);
        let mg = f.object::<TMultiGraph>("TMultiGraph")?;
        let graphs = mg.graphs().unwrap();
        assert_eq!(graphs.len(), 2);
        assert_eq!(graphs.entries().next().unwrap().1, b"LP");
        let errors = f.object::<TGraphMultiErrors>("TGraphMultiErrors")?;
        assert_eq!(errors.y_errors().len(), 2);
        assert_eq!(errors.y_errors().nth(1).unwrap().0, [0.2, 0.3, 0.4]);
        let limit = f.object::<TConfidenceLevel>("TConfidenceLevel")?;
        assert_eq!(limit.signal(), [5., 4., 6.]);
        let h = f.object::<TH1D>("box-hist")?;
        assert!(matches!(
            h.functions().entries().next(),
            Some((Some(CollectionValue::TBox(_)), b"same"))
        ));
        let list = f.object::<TList>("TList")?;
        assert_eq!(list.name(), b"ordered");
        let entries = list.entries().collect::<Vec<_>>();
        assert_eq!(entries.len(), 3);
        assert!(std::ptr::eq(entries[0].0.unwrap(), entries[2].0.unwrap()));
        assert_eq!(entries[0].1, b"first");
        assert_eq!(entries[2].1, b"again");
        for name in ["clones", "columns"] {
            let clones = f.object::<TClonesArray>(name)?;
            assert_eq!(clones.name(), b"names");
            assert_eq!(clones.element_class(), b"TObjString");
            assert_eq!(clones.len(), 3);
            assert_eq!(clones.get(1).unwrap().string_bytes(), Some(b"".as_slice()));
            let Some(CollectionValue::TObjString { object, value }) = clones.get(2) else {
                panic!()
            };
            assert_eq!(object.unique_id, 42);
            assert_eq!(value.as_bytes(), b"last");
        }
        let momenta = f.object::<TClonesArray>("momenta")?;
        assert!(momenta.get(1).is_none());
        let Some(CollectionValue::TLorentzVector(p)) = momenta.get(2) else {
            panic!()
        };
        assert_eq!(p.energy, 5.);
        let sparse = f.object::<TObjArray>("TObjArray")?;
        assert_eq!((sparse.len(), sparse.lower_bound()), (4, -2));
        assert!(sparse.get(-3).is_none() && sparse.get(0).is_none());
        assert_eq!(sparse.get(-2).unwrap().string_bytes().unwrap(), b"entry A");
        assert_eq!(sparse.get(1).unwrap().string_bytes().unwrap(), b"entry B");
        let map = f.object::<TMap>("TMap")?;
        let (k, v) = map.pairs().next().unwrap();
        assert_eq!(k.unwrap().string_bytes().unwrap(), b"entry A");
        assert_eq!(v.unwrap().string_bytes().unwrap(), b"entry B");
    }
    if requested.is_none() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

#[test]
fn construct_nested_objects() -> Result<(), Box<dyn std::error::Error>> {
    let path = temporary("new");
    let mut writer = froot::create(&path)?;
    let inner = TList::new(
        "vectors",
        [
            TVector3::new(1., 2., 3.).into(),
            CollectionValue::string("end"),
        ],
    );
    writer.write_object(
        "array",
        &TObjArray::new("array", 4, [None, Some(inner.into())]),
    )?;
    writer.write_object("empty", &TArrayI::new([]))?;
    let vector = || Some(TVector3::new(1., 2., 3.).into());
    assert!(
        TClonesArray::new(
            "mixed",
            0,
            [vector(), Some(CollectionValue::string("unexpected"))]
        )
        .is_err()
    );
    let clones = TClonesArray::new("vectors", -2, [vector(), None, vector()])?;
    writer.write_object("clones", &clones)?;
    let mut bits = TBits::new(9);
    assert!(bits.set(9, true).is_err());
    bits.set(8, true)?;
    writer.write_object("bits", &bits)?;
    assert!(TMatrixD::new(1, 2, [1.]).is_err());
    assert!(TMatrixDSym::from_upper_triangle(usize::MAX, []).is_err());
    writer.write_object(
        "matrix",
        &TMatrixDSym::from_upper_triangle(2, [1., 2., 3.])?,
    )?;
    writer.finish()?;
    let file = froot::open(&path)?;
    let clones = file.object::<TClonesArray>("clones")?;
    assert_eq!(clones.lower_bound(), -2);
    assert!(clones.get(-1).is_none());
    assert!(matches!(clones.get(-2), Some(CollectionValue::TVector3(v)) if v.z == 3.));
    let array = file.object::<TObjArray>("array")?;
    let Some(CollectionValue::TList(list)) = array.get(5) else {
        panic!()
    };
    assert!(
        matches!(list.entries().next().unwrap().0,Some(CollectionValue::TVector3(v)) if v.z == 3.)
    );
    assert_eq!(file.object::<TMatrixDSym>("matrix")?.get(1, 0), Some(&2.));
    assert_eq!(file.object::<TBits>("bits")?.get(8), Some(true));
    assert!(file.object::<TArrayI>("empty")?.as_slice().is_empty());
    drop(file);
    std::fs::remove_file(path)?;
    Ok(())
}

#[test]
fn skim_ntuple_classes() -> Result<(), Box<dyn std::error::Error>> {
    let input = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/native_objects/trees.root"
    ))?;
    let requested = std::env::var_os("FROOT_TUPLE_OUTPUT");
    let path = requested
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| temporary("tuples"));
    let options = WriteOptions::automatic(1)?;
    #[cfg(feature = "zlib")]
    let options = options.with_compression(WriteCompression::Zlib { level: 4 });
    let mut output = PathWriter::create(&path, options)?;
    for name in ["float", "double"] {
        let source = input.tree(name)?;
        let mut skim = output.create_tree(format!("selected_{name}"), source.schema())?;
        for row in source.rows()?.skip(1).step_by(2) {
            skim.append(&row?)?;
        }
    }
    output.create_tree("empty", input.tree("float")?.schema())?;
    let dense = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/clones_memberwise/events.root"
    ))?;
    for key in ["v3s", "p4s"] {
        output.write_object(key, &dense.object::<TClonesArray>(key)?)?;
    }
    output.finish()?;
    let file = froot::open(&path)?;
    let p4s = file.object::<TClonesArray>("p4s")?;
    let Some(CollectionValue::TLorentzVector(p)) = p4s.get(-2) else {
        panic!()
    };
    assert_eq!(p.object.unique_id, 1001);
    assert_eq!((p.momentum.z, p.energy), (101.75, 111.25));
    let v3s = file.object::<TClonesArray>("v3s")?;
    let Some(CollectionValue::TVector3(v)) = v3s.get(0) else {
        panic!()
    };
    assert_eq!((v.x, v.y, v.z), (103.25, -103.25, 103.75));
    for (key, class, version, entries) in [
        ("selected_float", "TNtuple", 2, 2),
        ("selected_double", "TNtupleD", 1, 2),
        ("empty", "TNtuple", 2, 0),
    ] {
        let tree = file.tree(key)?;
        let outer = tree.schema().metadata_classes().next().unwrap();
        assert_eq!(outer.name, class.as_bytes());
        assert_eq!(outer.version, version);
        assert_eq!(tree.entries(), entries);
    }
    assert_eq!(
        file.tree("selected_float")?
            .branch::<f32>("y")?
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?,
        [-1., -3.]
    );
    assert_eq!(
        file.tree("selected_double")?
            .branch::<f64>("y")?
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?,
        [0.25, 0.75]
    );
    drop(file);
    if requested.is_none() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

#[test]
fn read_ntuple_and_compact_leaves() -> Result<(), Box<dyn std::error::Error>> {
    let file = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/native_objects/trees.root"
    ))?;
    let tuple = file.tree("float")?;
    assert_eq!(
        tuple
            .branch::<f32>("y")?
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?,
        [0., -1., -2., -3.]
    );
    let tuple = file.tree("double")?;
    assert_eq!(
        tuple
            .branch::<f64>("y")?
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?,
        [0., 0.25, 0.5, 0.75]
    );
    let tree = file.tree("leaves")?;
    let row = tree.rows()?.next().unwrap()?;
    assert_eq!(row.get::<i64>("signed")?, -3);
    assert_eq!(row.get::<u64>("unsigned")?, 400);
    assert_eq!(row.get::<f32>("half")?, -3.25);
    assert_eq!(row.get::<f64>("low")?, 0.125);
    let vector = row.schema().field_named(b"vector")?.unwrap();
    let doubles = row.schema().field_named(b"doubles")?.unwrap();
    assert_eq!(
        row.view().fixed_array(&vector)?.values(),
        PrimitiveSlice::F32(&[0.5, -1., 3.5])
    );
    assert_eq!(
        row.view().fixed_array(&doubles)?.values(),
        PrimitiveSlice::F64(&[1.25, -4.5])
    );
    Ok(())
}

#[test]
#[ignore = "requires pinned upstream checkouts and the default compression features"]
fn upstream_samples() -> Result<(), Box<dyn std::error::Error>> {
    let root =
        PathBuf::from(std::env::var_os("FROOT_MODEL_SAMPLES").expect("set FROOT_MODEL_SAMPLES"));
    let data = root.join("go-hep/groot/testdata");
    for mode in ["no", "with"] {
        let file = froot::open(data.join(format!("tclonesarray-{mode}-streamerbypass.root")))?;
        let clones = file.object::<TClonesArray>("clones")?;
        let strings = clones
            .slots()
            .iter()
            .map(|v| v.as_ref().unwrap().string_bytes().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(strings, [b"Elem-0".as_slice(), b"elem-1", b"Elem-20"]);
    }
    assert_eq!(
        froot::open(data.join("uproot/uproot-issue-172.root"))?
            .object::<TParameter<i32>>("eventsProcessed")?
            .value(),
        10
    );
    let g4like = froot::open(data.join("g4-like.root"))?;
    // Geant4 stores an explicit offset for each scalar in TTree v5.
    let tree = g4like.tree("mytree")?;
    assert_eq!(tree.entries(), 5);
    let scalar = tree.schema().field_named(b"i32")?.unwrap();
    assert!(
        tree.prepare(&scalar)?
            .explain()
            .branches()
            .next()
            .unwrap()
            .uses_entry_offsets
    );
    assert_eq!(
        tree.branch::<i32>("i32")?
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?,
        [1, 2, 3, 4, 5]
    );
    let rows = tree.rows()?.collect::<Result<Vec<_>, _>>()?;
    let field = rows[0].schema().field_named(b"slif64")?.unwrap();
    for (i, row) in rows.iter().enumerate() {
        let expected = (i..i * 2).map(|n| n as f64).collect::<Vec<_>>();
        assert_eq!(
            row.view().primitive_sequence(&field)?.values(),
            PrimitiveSlice::F64(&expected)
        );
    }
    let path = temporary("g4-skim");
    let mut copy = froot::create(&path)?;
    let mut target = copy.create_tree("events", tree.schema())?;
    for row in &rows {
        target.append(row)?;
    }
    copy.finish()?;
    {
        let saved = froot::open(&path)?;
        let reread = saved
            .tree("events")?
            .rows()?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(rows.len(), reread.len());
        let output = reread[0].schema().field_named(b"slif64")?.unwrap();
        for (old, new) in rows.iter().zip(&reread) {
            assert_eq!(old.get::<f64>("f64")?, new.get::<f64>("f64")?);
            assert_eq!(
                old.view().primitive_sequence(&field)?.values(),
                new.view().primitive_sequence(&output)?.values()
            );
        }
    }
    std::fs::remove_file(path)?;

    // Every Geant4 vector has the same checksum. A contradictory
    // TStreamerSTL element code must still prevent decoding.
    let mut bytes = std::fs::read(data.join("g4-like.root"))?;
    let tag = b"vector<double>\x00\x00\x00\x01\x00\x00\x00\x08";
    let at = bytes.windows(tag.len()).position(|v| v == tag).unwrap();
    bytes[at + tag.len() - 1] = 5;
    let invalid =
        RootFile::from_source(froot::io::MemorySource::new(bytes), ReadOptions::default())?;
    let other = invalid.tree("mytree")?;
    assert_eq!(
        other
            .prepare(&other.schema().field_named(b"slif64")?.unwrap())
            .err()
            .unwrap()
            .kind,
        ErrorKind::Unsupported
    );
    assert_eq!(other.branch::<i32>("i32")?.into_iter().next().unwrap()?, 1);

    let merged = froot::open(data.join("g4-merge.root"))?;
    let entries = merged
        .tree("Photons")?
        .branch::<f64>("fX")?
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(entries.len(), 2865);
    assert_eq!(entries[0], 0.12123017145693009);
    assert_eq!(entries[2864], 0.12064045978318419);

    let scan = froot::open(data.join("uproot/issue21.root"))?;
    let mass = scan
        .tree("nllscan")?
        .branch::<f64>("mH")?
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!((mass.len(), mass[0], mass[60]), (61, 124., 126.));
    let g4 = froot::open(data.join("g4-hist.root"))?;
    for key in g4.keys() {
        let key = key?;
        match key.class_name() {
            b"TH1D" => {
                g4.object_at::<TH1D>(&key)?;
            }
            b"TH2D" => {
                g4.object_at::<TH2D>(&key)?;
            }
            _ => {}
        }
    }
    assert_eq!(g4.object::<TH1D>("edep_inner")?.bins().len(), 200);
    let mut versions = std::collections::BTreeMap::new();
    for file in std::fs::read_dir(data.join("uproot"))? {
        let path = file?.path();
        if !path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("sample-5.")
            || path.extension().unwrap_or_default() != "root"
        {
            continue;
        }
        let file = froot::open(&path)?;
        let tree = file.tree("sample")?;
        assert_eq!(tree.entries(), 30);
        let version = tree
            .schema()
            .metadata_classes()
            .find(|m| m.name == b"TTree")
            .unwrap()
            .version;
        *versions.entry(version).or_insert(0) += 1;
        macro_rules! values {
            ($ty:ty, $name:literal, $expected:expr) => {
                assert_eq!(
                    tree.branch::<$ty>($name)?
                        .into_iter()
                        .collect::<Result<Vec<_>, _>>()?,
                    ($expected).collect::<Vec<$ty>>(),
                    "{}",
                    path.display()
                );
            };
        }
        values!(i32, "i4", -15..15);
        values!(i64, "i8", -15..15);
        values!(u32, "u4", 0..30);
    }
    assert_eq!(versions, [(16, 4), (17, 2), (18, 8), (19, 3)].into());

    for name in ["tformula.root", "tformula-v14.root"] {
        let file = froot::open(data.join(name))?;
        for key in ["func1", "func2", "func3", "func4"] {
            file.object::<TF1>(key)?;
        }
        file.object::<TF1NormSum>("fnorm")?;
        file.object::<TF1Convolution>("fconv")?;
    }
    let file = froot::open(data.join("tgme.root"))?;
    file.object::<TGraphMultiErrors>("gme")?;
    file.object::<TMultiGraph>("mg")?;
    let file = froot::open(data.join("tefficiency.root"))?;
    for key in ["eff1", "eff2", "eff3"] {
        file.object::<TEfficiency>(key)?;
    }
    let file = froot::open(data.join("tconfidence-level.root"))?;
    file.object::<TConfidenceLevel>("clvl")?;
    file.object::<TEfficiency>("eff")?;
    file.object::<TLimit>("limit")?;
    file.object::<TLimitDataSource>("dsrc")?;
    froot::open(data.join("tscatter.root"))?.object::<TScatter>("scatter")?;
    froot::open(data.join("tcanvas.root"))?.object::<TCanvas>("c1")?;
    froot::open(data.join("embedded-tbox.root"))?.object::<TH1F>("h1")?;

    let data = root.join("UnROOT.jl/test/samples");
    let nano = froot::open(data.join("nanoAOD_2015_CMS_Open_Data_ttbar.root"))?;
    let lumis = nano
        .tree("Events")?
        .branch::<u32>("luminosityBlock")?
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!((lumis.len(), lumis[0], lumis[199]), (200, 2272915, 2272920));
    let vector = froot::open(data.join("TVectorT-double_on_top_level.root"))?
        .object::<TVectorD>("vector_double")?;
    assert_eq!(vector.values(), &[1.1, 2.2, 3.3]);
    let h = froot::open(data.join("th3i_parseTH_test.root"))?.object::<TH3I>("th3i")?;
    assert_eq!(h.bin([2, 3, 1]), Some(60));
    assert_eq!(h.bins().sum::<i32>(), 210);
    assert_eq!(
        froot::open(data.join("issue116.root"))?
            .object::<TParameter<i64>>("NumberOfPrimaries")?
            .value(),
        1
    );
    let km = froot::open(data.join("km3net_online.root"))?;
    assert_eq!(km.tree("KM3NET_TIMESLICE_L1")?.entries(), 3);
    let km = froot::open(data.join("km3net_dst_v5.1_10events.root"))?;
    assert_eq!(km.tree("E")?.entries(), 10);
    let f = froot::open(data.join("ttreeindex.root"))?;
    let index = f.tree("t")?.index()?.unwrap();
    assert_eq!(index.major_values(), &[1, 1, 2, 2, 3, 3]);
    assert_eq!(index.minor_values().unwrap(), &[1, 2, 1, 2, 1, 2]);
    assert_eq!(index.entry_numbers(), &[3, 1, 2, 5, 0, 4]);
    let histogram = froot::open(data.join("dedx2COMET.root"))?.object::<TH1D>("h1")?;
    assert_eq!(histogram.entries(), 999999.);
    assert_eq!(histogram.bins().len(), 100);
    let file = froot::open(data.join("TNtuple.root"))?;
    assert_eq!(
        file.tree("n1")?
            .branch::<f32>("x")?
            .into_iter()
            .next()
            .unwrap()?,
        0.
    );
    let file = froot::open(data.join("TNtupleD.root"))?;
    assert_eq!(
        file.tree("n1")?
            .branch::<f64>("x")?
            .into_iter()
            .next()
            .unwrap()?,
        0.
    );
    let file = froot::open(data.join("TLeafG.root"))?;
    assert_eq!(
        file.tree("TOA")?
            .branch::<i64>("TOA_NS")?
            .into_iter()
            .next()
            .unwrap()?,
        1_675_274_976_213_420_032
    );
    let file = froot::open(data.join("roofit_result_synthetic.root"))?;
    let fit = file.object::<RooFitResult>("fit_full")?;
    assert_eq!(fit.status, 3);
    assert_eq!(
        fit.final_parameters().unwrap().get("x").unwrap().value(),
        1.5
    );
    assert_eq!(fit.covariance_matrix().unwrap().values(), &[4., 3., 9.]);
    assert!(
        file.object::<RooFitResult>("fit_nocov")?
            .covariance_matrix()
            .is_none()
    );

    let file = froot::open(data.join("roofit_result_realworld.root"))?;
    let fit = file.object::<RooFitResult>("nll")?;
    assert_eq!(fit.constant_parameters().unwrap().len(), 82);
    assert_eq!(fit.initial_parameters().unwrap().len(), 389);
    assert_eq!(fit.final_parameters().unwrap().len(), 389);
    assert_eq!(
        fit.final_parameters()
            .unwrap()
            .get("SI2_00")
            .unwrap()
            .value(),
        -1.8252763390685456
    );
    let path = temporary("fit");
    let mut out = froot::create(&path)?;
    out.write_object("fit", &fit)?;
    out.finish()?;
    let copy = froot::open(&path)?.object::<RooFitResult>("fit")?;
    assert_eq!(
        copy.covariance_matrix().unwrap().values(),
        fit.covariance_matrix().unwrap().values()
    );
    assert_eq!(copy.global_correlations(), fit.global_correlations());
    std::fs::remove_file(path)?;
    Ok(())
}

#[test]
#[ignore = "requires scikit-hep-testdata's uproot-issue-418.root"]
fn star_tables() -> Result<(), Box<dyn std::error::Error>> {
    let source =
        PathBuf::from(std::env::var_os("FROOT_MODEL_SAMPLES").expect("set FROOT_MODEL_SAMPLES"))
            .join("uproot-issue-418.root");
    let file = froot::open(&source)?;
    let event = file.object::<StIOEvent>("geantBranch.0000000123.0000000322")?;
    let destination = std::env::var_os("FROOT_STAR_OUTPUT");
    let path = destination
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| temporary("star"));
    let mut out = froot::create(&path)?;
    out.write_object("event", &event)?;
    let table = event.table("g2t_pythia").unwrap();
    out.write_object("table", table)?;
    out.write_object("descriptor", table.schema())?;
    out.write_object("dataset", &table.schema().dataset)?;
    out.finish()?;
    let file = froot::open(&path)?;
    let copy = file.object::<StIOEvent>("event")?;
    let descriptor = file.object::<TTableDescriptor>("descriptor")?;
    assert_eq!(descriptor.columns().count(), 11);
    let dataset = file.object::<TDataSet>("dataset")?;
    let child = dataset.children().next().unwrap();
    assert_eq!(child.name(), b".comments");
    assert_eq!(child.children().count(), 11);
    for e in [&event, &copy] {
        assert_eq!(e.run_number(), 123);
        assert_eq!(e.tables().count(), 16);
        assert_eq!(
            e.table("g2t_pythia").unwrap().get(0, "subprocess_id", 0)?,
            ScalarValue::I32(1)
        );
        let tracks = e.table("g2t_track").unwrap();
        assert_eq!(tracks.len(), 169);
        assert!(tracks.get(169, "id", 0).is_err());
        assert!(tracks.get(0, "id", 1).is_err());
        assert_eq!(tracks.schema().columns().count(), 78);
        assert_eq!(
            e.tables()
                .nth(7)
                .unwrap()
                .schema()
                .dataset
                .children()
                .count(),
            1
        );
        assert!(std::ptr::eq(
            e.tables().nth(7).unwrap().schema(),
            e.tables().nth(8).unwrap().schema()
        ));
    }
    assert_eq!(
        file.object::<TTable>("table")?.get(0, "subprocess_id", 0)?,
        ScalarValue::I32(1)
    );
    drop(file);
    if destination.is_none() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}
