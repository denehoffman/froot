use std::path::PathBuf;

use froot::{Error, File, Object};

const COMPRESSED_TITLE_REPETITIONS: usize = 128;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("data")
        .join(name)
}

#[test]
fn reads_tnamed_object_from_key() {
    let file = File::open(fixture_path("keys.root")).unwrap();

    let object = file.key("dup;1").unwrap().read().unwrap();

    assert_eq!(object.class_name(), "TNamed");
    assert_eq!(object.name(), "dup");
    assert_eq!(object.title(), "first cycle");

    match object {
        Object::Named(named) => {
            assert_eq!(named.name(), "dup");
            assert_eq!(named.title(), "first cycle");
        }
        _ => panic!("unexpected object variant"),
    }
}

#[test]
fn reads_latest_cycle_tnamed_object() {
    let file = File::open(fixture_path("keys.root")).unwrap();

    let object = file.key("dup").unwrap().read().unwrap();

    assert_eq!(object.class_name(), "TNamed");
    assert_eq!(object.name(), "dup");
    assert_eq!(object.title(), "second cycle");
}

#[test]
fn propagates_missing_key_before_read() {
    let file = File::open(fixture_path("keys.root")).unwrap();

    let error = file.key("missing").unwrap_err();

    match error {
        Error::MissingPath { path, .. } => assert_eq!(path, "missing"),
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn reads_zlib_compressed_tnamed_object() {
    let file = File::open(fixture_path("compressed_named.root")).unwrap();

    let key = file.key("compressed").unwrap();
    assert!(key.compressed_bytes() - u32::from(key.key_len()) < key.uncompressed_bytes());

    let object = key.read().unwrap();

    assert_eq!(object.class_name(), "TNamed");
    assert_eq!(object.name(), "compressed");
    assert_eq!(object.title(), compressed_title());
}

fn compressed_title() -> String {
    "zlib payload ".repeat(COMPRESSED_TITLE_REPETITIONS)
}
