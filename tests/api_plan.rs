use std::fs::File as FsFile;
use std::path::PathBuf;
use std::thread;

use froot::{Error, File, UnsupportedKind};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("data")
        .join(name)
}

#[test]
fn plans_path_backed_batches_without_decoding_immediately() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let plan = tree.select(["i", "arr"]).unwrap().plan_batches(2).unwrap();
    assert_eq!(plan.entries_per_batch(), 2);
    assert_eq!(plan.batch_count(), 2);
    assert!(!plan.is_empty());
    assert!(plan.batch(2).is_none());

    let planned = plan.batches().collect::<Vec<_>>();
    assert_eq!(planned.len(), 2);
    assert_eq!(planned[0].index(), 0);
    assert_eq!(planned[0].entry_range(), 0..2);
    assert_eq!(planned[1].index(), 1);
    assert_eq!(planned[1].entry_range(), 2..3);

    let second = planned[1].read().unwrap();
    assert_eq!(second.entry_start(), 2);
    assert_eq!(second.entry_count(), 1);
    assert_eq!(
        second
            .column::<i32>("i")
            .unwrap()
            .iter()
            .collect::<Vec<_>>(),
        vec![3]
    );
    assert_eq!(
        second
            .column::<[i32; 2]>("arr")
            .unwrap()
            .iter()
            .collect::<Vec<_>>(),
        vec![[2, 12]]
    );
}

#[test]
fn planned_batches_respect_current_selection_position() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let mut selection = tree.select(["i"]).unwrap();
    let first = selection.next().unwrap().unwrap();
    assert_eq!(first.get::<i32>("i").unwrap(), 1);

    let plan = selection.plan_batches(2).unwrap();
    assert_eq!(plan.batch_count(), 1);

    let batch = plan.batch(0).unwrap().read().unwrap();
    assert_eq!(batch.entry_start(), 1);
    assert_eq!(batch.entry_count(), 2);
    assert_eq!(
        batch.column::<i32>("i").unwrap().iter().collect::<Vec<_>>(),
        vec![2, 3]
    );
}

#[test]
fn planned_batches_support_user_managed_parallel_reads() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let planned = tree
        .select(["n", "values"])
        .unwrap()
        .plan_batches(2)
        .unwrap()
        .batches()
        .collect::<Vec<_>>();

    let mut handles = Vec::new();
    for batch in planned.into_iter().rev() {
        handles.push(thread::spawn(move || {
            let read = batch.read().unwrap();
            let counts = read.column::<i32>("n").unwrap().iter().collect::<Vec<_>>();
            let values = read
                .column_slice::<f32>("values")
                .unwrap()
                .iter()
                .map(|row| row.iter().collect::<Vec<_>>())
                .collect::<Vec<_>>();
            (read.entry_start(), counts, values)
        }));
    }

    let mut results = handles
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .collect::<Vec<_>>();
    results.sort_by_key(|(entry_start, _, _)| *entry_start);

    assert_eq!(
        results,
        vec![
            (0, vec![0, 1], vec![vec![], vec![10.25]]),
            (
                2,
                vec![3, 2],
                vec![vec![20.25, 21.25, 22.25], vec![30.25, 31.25]],
            ),
            (4, vec![4], vec![vec![40.25, 41.25, 42.25, 43.25]]),
        ]
    );
}

#[test]
fn plan_batches_reject_zero_entries_per_batch() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let error = tree.select(["i"]).unwrap().plan_batches(0).unwrap_err();
    match error {
        Error::Format { kind, .. } => {
            assert_eq!(
                kind,
                froot::FormatErrorKind::InvalidLength {
                    field: "Selection::plan_batches entries_per_batch",
                    value: 0,
                }
            );
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn plan_batches_reject_reader_sources() {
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
}
