use std::fs::File as FsFile;
use std::io::Cursor;
use std::path::PathBuf;

use froot::{Error, File, FormatErrorKind};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("data")
        .join(name)
}

#[test]
fn opens_root_file_from_path() {
    let path = fixture_path("empty.root");

    let file = File::open(&path).unwrap();

    assert_eq!(file.path(), Some(path.as_path()));
    assert_eq!(file.format_version(), 63301);
}

#[test]
fn opens_root_file_from_reader() {
    let reader = FsFile::open(fixture_path("empty.root")).unwrap();

    let file = File::from_reader(reader).unwrap();

    assert_eq!(file.path(), None);
    assert_eq!(file.format_version(), 63301);
}

#[test]
fn rejects_bad_magic() {
    let error = File::from_reader(Cursor::new(b"not a root file".to_vec())).unwrap_err();

    match error {
        Error::Format {
            kind: FormatErrorKind::BadMagic,
            ..
        } => {}
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn rejects_truncated_header() {
    let error = File::from_reader(Cursor::new(b"root".to_vec())).unwrap_err();

    match error {
        Error::Format {
            kind: FormatErrorKind::Truncated {
                section: "file header",
            },
            ..
        } => {}
        other => panic!("unexpected error: {other:?}"),
    }
}
