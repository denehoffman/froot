#![cfg(feature = "rayon")]

use std::fs::File as FsFile;
use std::path::PathBuf;

use froot::{Error, File, Result as FrootResult, UnsupportedKind};
use rayon::prelude::*;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("data")
        .join(name)
}

#[test]
fn par_batches_reads_path_backed_batches() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.tree("Events").unwrap();

    let batches = tree
        .select(["n", "values"])
        .unwrap()
        .par_batches(2)
        .unwrap()
        .collect::<Vec<_>>()
        .into_iter()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(batches.len(), 3);

    assert_eq!(batches[0].entry_start(), 0);
    assert_eq!(
        batches[0]
            .column::<i32>("n")
            .unwrap()
            .iter()
            .collect::<Vec<_>>(),
        vec![0, 1]
    );
    assert_eq!(
        batches[0]
            .column_slice::<f32>("values")
            .unwrap()
            .iter()
            .map(|row| row.iter().collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        vec![vec![], vec![10.25]]
    );

    assert_eq!(batches[1].entry_start(), 2);
    assert_eq!(
        batches[1]
            .column::<i32>("n")
            .unwrap()
            .iter()
            .collect::<Vec<_>>(),
        vec![3, 2]
    );

    assert_eq!(batches[2].entry_start(), 4);
    assert_eq!(
        batches[2]
            .column::<i32>("n")
            .unwrap()
            .iter()
            .collect::<Vec<_>>(),
        vec![4]
    );
}

#[test]
fn par_batches_rejects_reader_sources() {
    let reader = FsFile::open(fixture_path("flat_primitives.root")).unwrap();
    let file = File::from_reader(reader).unwrap();
    let tree = file.tree("Events").unwrap();

    let result = tree.select(["i"]).unwrap().par_batches(2);
    let error = result.err().unwrap();

    match error {
        Error::Unsupported { kind, .. } => {
            assert_eq!(
                kind,
                UnsupportedKind::Feature {
                    name: "parallel batches require File::open(path)",
                }
            );
        }
        other => panic!("unexpected error: {other:?}"),
    }
}
