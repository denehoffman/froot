use std::fs::File as FsFile;
use std::io::Cursor;
use std::path::PathBuf;

use froot::{Error, File, FormatErrorKind, UnsupportedKind};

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
fn path_and_reader_sources_support_the_same_sequential_tree_reads() {
    let path_file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let reader = FsFile::open(fixture_path("flat_primitives.root")).unwrap();
    let reader_file = File::from_reader(reader).unwrap();

    let path_tree = path_file.read::<froot::Tree>("Events").unwrap();
    let reader_tree = reader_file.read::<froot::Tree>("Events").unwrap();

    let path_values = path_tree
        .branch("i")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    let reader_values = reader_tree
        .branch("i")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(path_values, reader_values);

    let path_batch = path_tree
        .select(["i", "arr"])
        .unwrap()
        .batches(2)
        .unwrap()
        .nth(1)
        .unwrap()
        .unwrap();
    let reader_batch = reader_tree
        .select(["i", "arr"])
        .unwrap()
        .batches(2)
        .unwrap()
        .nth(1)
        .unwrap()
        .unwrap();

    assert_eq!(path_batch.entry_start(), reader_batch.entry_start());
    assert_eq!(path_batch.entry_count(), reader_batch.entry_count());
    assert_eq!(
        path_batch
            .column::<i32>("i")
            .unwrap()
            .iter()
            .collect::<Vec<_>>(),
        reader_batch
            .column::<i32>("i")
            .unwrap()
            .iter()
            .collect::<Vec<_>>()
    );
    assert_eq!(
        path_batch
            .column::<[i32; 2]>("arr")
            .unwrap()
            .iter()
            .collect::<Vec<_>>(),
        reader_batch
            .column::<[i32; 2]>("arr")
            .unwrap()
            .iter()
            .collect::<Vec<_>>()
    );
}

#[test]
fn reader_sources_reject_path_only_capabilities() {
    let reader = FsFile::open(fixture_path("flat_primitives.root")).unwrap();
    let file = File::from_reader(reader).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let error = tree.select(["i"]).unwrap().plan_batches(2).unwrap_err();
    match error {
        Error::Unsupported { kind, .. } => {
            assert_eq!(
                kind,
                UnsupportedKind::Feature {
                    name: "planned batches require File::open(path)",
                }
            );
        }
        other => panic!("unexpected error: {other:?}"),
    }

    #[cfg(feature = "rayon")]
    {
        match tree.select(["i"]).unwrap().par_batches(2) {
            Err(Error::Unsupported { kind, .. }) => {
                assert_eq!(
                    kind,
                    UnsupportedKind::Feature {
                        name: "parallel batches require File::open(path)",
                    }
                );
            }
            Ok(_) => panic!("expected reader-backed par_batches to be unsupported"),
            Err(other) => panic!("unexpected error: {other:?}"),
        }

        match tree.branch("i").unwrap().par_iter::<i32>() {
            Err(Error::Unsupported { kind, .. }) => {
                assert_eq!(
                    kind,
                    UnsupportedKind::Feature {
                        name: "parallel iteration requires File::open(path)",
                    }
                );
            }
            Ok(_) => panic!("expected reader-backed par_iter to be unsupported"),
            Err(other) => panic!("unexpected error: {other:?}"),
        }
    }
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
