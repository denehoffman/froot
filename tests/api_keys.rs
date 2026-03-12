use std::fs::File as FsFile;
use std::path::PathBuf;

use froot::{Error, File};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("data")
        .join(name)
}

#[test]
fn lists_no_keys_for_empty_file() {
    let file = File::open(fixture_path("empty.root")).unwrap();

    let keys = file.keys().unwrap();

    assert!(keys.is_empty());
}

#[test]
fn lists_top_level_keys_from_path() {
    let file = File::open(fixture_path("keys.root")).unwrap();

    let keys = file.keys().unwrap();

    assert_eq!(keys.len(), 3);

    assert_eq!(keys[0].path(), "dup");
    assert_eq!(keys[0].name(), "dup");
    assert_eq!(keys[0].title(), "second cycle");
    assert_eq!(keys[0].class_name(), "TNamed");
    assert_eq!(keys[0].cycle(), 2);
    assert!(keys[0].compressed_bytes() > 0);
    assert!(keys[0].uncompressed_bytes() > 0);
    assert!(keys[0].seek_key() > 0);

    assert_eq!(keys[1].name(), "dup");
    assert_eq!(keys[1].title(), "first cycle");
    assert_eq!(keys[1].cycle(), 1);

    assert_eq!(keys[2].name(), "unique");
    assert_eq!(keys[2].title(), "standalone");
    assert_eq!(keys[2].cycle(), 1);
}

#[test]
fn lists_top_level_keys_from_reader() {
    let reader = FsFile::open(fixture_path("keys.root")).unwrap();
    let file = File::from_reader(reader).unwrap();

    let keys = file.keys().unwrap();

    assert_eq!(keys.len(), 3);
    assert_eq!(keys[0].name(), "dup");
    assert_eq!(keys[0].cycle(), 2);
    assert_eq!(keys[2].name(), "unique");
}

#[test]
fn looks_up_latest_cycle_by_default() {
    let file = File::open(fixture_path("keys.root")).unwrap();

    let key = file.key("dup").unwrap();

    assert_eq!(key.name(), "dup");
    assert_eq!(key.title(), "second cycle");
    assert_eq!(key.cycle(), 2);
}

#[test]
fn looks_up_explicit_cycle() {
    let file = File::open(fixture_path("keys.root")).unwrap();

    let key = file.key("dup;1").unwrap();

    assert_eq!(key.name(), "dup");
    assert_eq!(key.title(), "first cycle");
    assert_eq!(key.cycle(), 1);
}

#[test]
fn missing_name_returns_missing_path() {
    let file = File::open(fixture_path("keys.root")).unwrap();

    let error = file.key("missing").unwrap_err();

    match error {
        Error::MissingPath { path, .. } => assert_eq!(path, "missing"),
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn missing_explicit_cycle_returns_missing_path() {
    let file = File::open(fixture_path("keys.root")).unwrap();

    let error = file.key("dup;99").unwrap_err();

    match error {
        Error::MissingPath { path, .. } => assert_eq!(path, "dup;99"),
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn lists_nested_directory_keys() {
    let file = File::open(fixture_path("directories_keys.root")).unwrap();

    let keys = file.keys().unwrap();
    let observed: Vec<_> = keys
        .iter()
        .map(|key| {
            (
                key.path().to_owned(),
                key.class_name().to_owned(),
                key.cycle(),
            )
        })
        .collect();

    assert!(observed.contains(&("top".to_owned(), "TNamed".to_owned(), 1)));
    assert!(observed.contains(&("dir".to_owned(), "TDirectoryFile".to_owned(), 1)));
    assert!(observed.contains(&("dir/inside".to_owned(), "TNamed".to_owned(), 1)));
    assert!(observed.contains(&("dir/dup".to_owned(), "TNamed".to_owned(), 2)));
    assert!(observed.contains(&("dir/dup".to_owned(), "TNamed".to_owned(), 1)));
    assert!(observed.contains(&("dir/sub".to_owned(), "TDirectoryFile".to_owned(), 1)));
    assert!(observed.contains(&("dir/sub/deep".to_owned(), "TNamed".to_owned(), 1)));
    assert!(observed.contains(&("dir/sub/dup".to_owned(), "TNamed".to_owned(), 2)));
    assert!(observed.contains(&("dir/sub/dup".to_owned(), "TNamed".to_owned(), 1)));
}

#[test]
fn looks_up_nested_keys_by_canonical_path() {
    let file = File::open(fixture_path("directories_keys.root")).unwrap();

    let directory = file.key("dir/sub").unwrap();
    let latest = file.key("dir/sub/dup").unwrap();
    let first = file.key("dir/sub/dup;1").unwrap();

    assert_eq!(directory.path(), "dir/sub");
    assert_eq!(directory.class_name(), "TDirectoryFile");

    assert_eq!(latest.path(), "dir/sub/dup");
    assert_eq!(latest.title(), "deep second cycle");
    assert_eq!(latest.cycle(), 2);

    assert_eq!(first.path(), "dir/sub/dup");
    assert_eq!(first.title(), "deep first cycle");
    assert_eq!(first.cycle(), 1);
}

#[test]
fn missing_nested_path_returns_missing_path() {
    let file = File::open(fixture_path("directories_keys.root")).unwrap();

    let error = file.key("dir/sub/missing").unwrap_err();

    match error {
        Error::MissingPath { path, .. } => assert_eq!(path, "dir/sub/missing"),
        other => panic!("unexpected error: {other:?}"),
    }
}
