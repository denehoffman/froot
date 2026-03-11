use std::fs::File as FsFile;
use std::path::PathBuf;

use froot::File;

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
