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
    let tree = file.read::<froot::Tree>("Events").unwrap();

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
fn par_iter_reads_path_backed_flat_branches() {
    let file = File::open(fixture_path("codec_zlib.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let ints = tree
        .branch("i")
        .unwrap()
        .par_iter::<i32>()
        .unwrap()
        .collect::<Vec<_>>()
        .into_iter()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(ints[..5], [1, 2, 3, 4, 5]);
    assert_eq!(ints[255], 256);

    let arrays = tree
        .branch("arr")
        .unwrap()
        .par_iter::<[i32; 2]>()
        .unwrap()
        .collect::<Vec<_>>()
        .into_iter()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(arrays[42], [42, 52]);
    assert_eq!(arrays[255], [255, 265]);
}

#[test]
fn par_iter_reads_path_backed_string_branches() {
    let file = File::open(fixture_path("strings.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let labels = tree
        .branch("label")
        .unwrap()
        .par_iter::<String>()
        .unwrap()
        .collect::<Vec<_>>()
        .into_iter()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(labels[0], "");
    assert_eq!(labels[1], "alpha");
    assert_eq!(labels[2], "L".repeat(300));
    assert_eq!(labels[3], "omega value");
}

#[test]
fn par_iter_reads_path_backed_jagged_branches() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let values = tree
        .branch("values")
        .unwrap()
        .par_iter_jagged::<f32>()
        .unwrap()
        .collect::<Vec<_>>()
        .into_iter()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(
        values,
        vec![
            vec![],
            vec![10.25],
            vec![20.25, 21.25, 22.25],
            vec![30.25, 31.25],
            vec![40.25, 41.25, 42.25, 43.25],
        ]
    );
}

#[test]
fn par_iter_rejects_reader_sources() {
    let reader = FsFile::open(fixture_path("flat_primitives.root")).unwrap();
    let file = File::from_reader(reader).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let result = tree.branch("i").unwrap().par_iter::<i32>();
    let error = result.err().unwrap();

    match error {
        Error::Unsupported { kind, .. } => {
            assert_eq!(
                kind,
                UnsupportedKind::Feature {
                    name: "parallel iteration requires File::open(path)",
                }
            );
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn par_batches_rejects_reader_sources() {
    let reader = FsFile::open(fixture_path("flat_primitives.root")).unwrap();
    let file = File::from_reader(reader).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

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
