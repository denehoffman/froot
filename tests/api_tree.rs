use std::fs::File as FsFile;
use std::path::PathBuf;

use froot::{Error, ExpectedType, File, FoundType};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("data")
        .join(name)
}

#[test]
fn reads_flat_tree_metadata_from_path() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();

    let tree = file.tree("Events").unwrap();

    assert_eq!(tree.path(), "Events");
    assert_eq!(tree.name(), "Events");
    assert_eq!(tree.title(), "flat primitives");
    assert_eq!(tree.entry_count(), 3);
    assert_eq!(tree.branches().len(), 4);

    let i = tree.branch("i").unwrap();
    assert_eq!(i.path(), "Events/i");
    assert_eq!(i.title(), "i/I");
    assert_eq!(i.class_name(), "TBranch");
    assert_eq!(i.leaf_class_name(), "TLeafI");
    assert_eq!(i.type_name(), "Int_t");
    assert_eq!(i.fixed_len(), None);

    let x = tree.branch("x").unwrap();
    assert_eq!(x.path(), "Events/x");
    assert_eq!(x.title(), "x/F");
    assert_eq!(x.leaf_class_name(), "TLeafF");
    assert_eq!(x.type_name(), "Float_t");
    assert_eq!(x.fixed_len(), None);

    let y = tree.branch("y").unwrap();
    assert_eq!(y.path(), "Events/y");
    assert_eq!(y.title(), "y/D");
    assert_eq!(y.leaf_class_name(), "TLeafD");
    assert_eq!(y.type_name(), "Double_t");
    assert_eq!(y.fixed_len(), None);

    let arr = tree.branch("arr").unwrap();
    assert_eq!(arr.path(), "Events/arr");
    assert_eq!(arr.title(), "arr[2]/I");
    assert_eq!(arr.leaf_class_name(), "TLeafI");
    assert_eq!(arr.type_name(), "Int_t");
    assert_eq!(arr.fixed_len(), Some(2));
}

#[test]
fn reads_flat_tree_metadata_from_reader_and_key() {
    let reader = FsFile::open(fixture_path("flat_primitives.root")).unwrap();
    let file = File::from_reader(reader).unwrap();

    let tree = file.key("Events").unwrap().read_tree().unwrap();

    assert_eq!(tree.name(), "Events");
    assert_eq!(tree.entry_count(), 3);
    assert_eq!(tree.branches().len(), 4);
    assert_eq!(tree.branch("arr").unwrap().fixed_len(), Some(2));
}

#[test]
fn missing_tree_path_returns_missing_path() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();

    let error = file.tree("Missing").unwrap_err();

    match error {
        Error::MissingPath { path, .. } => assert_eq!(path, "Missing"),
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn missing_branch_returns_missing_path() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.tree("Events").unwrap();

    let error = tree.branch("missing").unwrap_err();

    match error {
        Error::MissingPath { path, .. } => assert_eq!(path, "missing"),
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn read_tree_on_non_tree_key_returns_schema_mismatch() {
    let file = File::open(fixture_path("keys.root")).unwrap();

    let error = file.key("dup").unwrap().read_tree().unwrap_err();

    match error {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected, ExpectedType::RootClass("TTree".to_owned()));
            assert_eq!(found, FoundType::RootClass("TNamed".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}
