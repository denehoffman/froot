use std::path::PathBuf;

use froot::{Error, File, FoundType};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("data")
        .join(name)
}

#[test]
fn batches_flat_columns_and_fixed_arrays() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let mut batches = tree.select(["i", "arr"]).unwrap().batches(2).unwrap();

    let first = batches.next().unwrap().unwrap();
    assert_eq!(first.entry_start(), 0);
    assert_eq!(first.entry_count(), 2);

    let i = first.column::<i32>("i").unwrap();
    assert_eq!(i.len(), 2);
    assert_eq!(i.get(0), Some(1));
    assert_eq!(i.get(1), Some(2));
    assert_eq!(i.iter().collect::<Vec<_>>(), vec![1, 2]);

    let arr = first.column::<[i32; 2]>("arr").unwrap();
    assert_eq!(arr.len(), 2);
    assert_eq!(arr.get(0), Some([0, 10]));
    assert_eq!(arr.get(1), Some([1, 11]));
    assert_eq!(arr.iter().collect::<Vec<_>>(), vec![[0, 10], [1, 11]]);

    let second = batches.next().unwrap().unwrap();
    assert_eq!(second.entry_start(), 2);
    assert_eq!(second.entry_count(), 1);
    assert_eq!(
        second
            .column::<[i32; 2]>("arr")
            .unwrap()
            .iter()
            .collect::<Vec<_>>(),
        vec![[2, 12]]
    );

    assert!(batches.next().is_none());
}

#[test]
fn batches_jagged_columns_with_borrowed_rows() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let mut batches = tree
        .select(["n", "values", "tags"])
        .unwrap()
        .batches(3)
        .unwrap();

    let first = batches.next().unwrap().unwrap();
    assert_eq!(first.entry_start(), 0);
    assert_eq!(first.entry_count(), 3);

    let n = first.column::<i32>("n").unwrap();
    assert_eq!(n.iter().collect::<Vec<_>>(), vec![0, 1, 3]);

    let values = first.column_slice::<f32>("values").unwrap();
    assert_eq!(values.len(), 3);
    assert!(values.row(0).unwrap().is_empty());
    assert_eq!(
        values.row(1).unwrap().iter().collect::<Vec<_>>(),
        vec![10.25]
    );
    assert_eq!(
        values.row(2).unwrap().iter().collect::<Vec<_>>(),
        vec![20.25, 21.25, 22.25]
    );

    let tags = first.column_slice::<i32>("tags").unwrap();
    assert_eq!(
        tags.iter()
            .map(|row| row.iter().collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        vec![vec![], vec![100], vec![200, 201, 202]]
    );

    let second = batches.next().unwrap().unwrap();
    assert_eq!(second.entry_start(), 3);
    assert_eq!(second.entry_count(), 2);
    assert_eq!(
        second
            .column_slice::<f32>("values")
            .unwrap()
            .iter()
            .map(|row| row.iter().collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        vec![vec![30.25, 31.25], vec![40.25, 41.25, 42.25, 43.25]]
    );
}

#[test]
fn batches_extended_integer_and_bool_columns() {
    let file = File::open(fixture_path("integer_matrix.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let mut batches = tree
        .select(["flag", "u16v", "bits", "wide"])
        .unwrap()
        .batches(2)
        .unwrap();

    let first = batches.next().unwrap().unwrap();
    assert_eq!(first.entry_start(), 0);
    assert_eq!(first.entry_count(), 2);

    let flag = first.column::<bool>("flag").unwrap();
    assert_eq!(flag.iter().collect::<Vec<_>>(), vec![true, false]);

    let u16v = first.column::<u16>("u16v").unwrap();
    assert_eq!(u16v.iter().collect::<Vec<_>>(), vec![2000, 2001]);

    let bits = first.column::<[bool; 2]>("bits").unwrap();
    assert_eq!(
        bits.iter().collect::<Vec<_>>(),
        vec![[true, false], [false, false]]
    );

    let wide = first.column::<[u64; 2]>("wide").unwrap();
    assert_eq!(
        wide.iter().collect::<Vec<_>>(),
        vec![
            [20_000_000_000, 30_000_000_000],
            [20_000_000_001, 30_000_000_001],
        ]
    );

    let second = batches.next().unwrap().unwrap();
    assert_eq!(second.entry_start(), 2);
    assert_eq!(second.entry_count(), 1);
    assert_eq!(second.column::<bool>("flag").unwrap().get(0), Some(true));
    assert_eq!(
        second.column::<[bool; 2]>("bits").unwrap().get(0),
        Some([true, true])
    );
}

#[test]
fn batches_jagged_integer_columns_with_borrowed_rows() {
    let file = File::open(fixture_path("jagged_integer_matrix.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let batch = tree
        .select(["flags", "deltas", "ids"])
        .unwrap()
        .batches(4)
        .unwrap()
        .next()
        .unwrap()
        .unwrap();

    let flags = batch.column_slice::<bool>("flags").unwrap();
    assert_eq!(
        flags
            .iter()
            .map(|row| row.iter().collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        vec![
            vec![],
            vec![false, true],
            vec![true],
            vec![false, true, false],
        ]
    );

    let deltas = batch.column_slice::<i16>("deltas").unwrap();
    assert_eq!(
        deltas
            .iter()
            .map(|row| row.iter().collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        vec![vec![], vec![9, 8], vec![19], vec![29, 28, 27]]
    );

    let ids = batch.column_slice::<u64>("ids").unwrap();
    assert_eq!(
        ids.iter()
            .map(|row| row.iter().collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        vec![
            vec![],
            vec![100_000_000_100, 100_000_000_101],
            vec![100_000_000_200],
            vec![100_000_000_300, 100_000_000_301, 100_000_000_302],
        ]
    );
}

#[test]
fn batch_iter_supports_standard_iterator_adapters() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let batch = tree
        .select(["y"])
        .unwrap()
        .batches(1)
        .unwrap()
        .nth(1)
        .unwrap()
        .unwrap();

    assert_eq!(batch.entry_start(), 1);
    assert_eq!(
        batch.column::<f64>("y").unwrap().iter().collect::<Vec<_>>(),
        vec![11.0]
    );
}

#[test]
fn batch_iter_size_hint_tracks_remaining_batches() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();
    let mut batches = tree.select(["i"]).unwrap().batches(2).unwrap();

    assert_eq!(batches.size_hint(), (1, Some(2)));
    let first = batches.next().unwrap().unwrap();
    assert_eq!(first.entry_start(), 0);
    assert_eq!(batches.size_hint(), (1, Some(1)));
    let second = batches.next().unwrap().unwrap();
    assert_eq!(second.entry_start(), 2);
    assert_eq!(batches.size_hint(), (0, Some(0)));
    assert!(batches.next().is_none());
}

#[test]
fn batch_iter_supports_large_nth_skips() {
    let file = File::open(fixture_path("codec_zlib.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let batch = tree
        .select(["i", "arr"])
        .unwrap()
        .batches(64)
        .unwrap()
        .nth(2)
        .unwrap()
        .unwrap();

    assert_eq!(batch.entry_start(), 128);
    assert_eq!(batch.entry_count(), 64);

    let i = batch.column::<i32>("i").unwrap();
    assert_eq!(i.get(0), Some(129));
    assert_eq!(i.get(63), Some(192));

    let arr = batch.column::<[i32; 2]>("arr").unwrap();
    assert_eq!(arr.get(0), Some([128, 138]));
    assert_eq!(arr.get(63), Some([191, 201]));
}

#[test]
fn batch_iter_nth_supports_jagged_batches() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let batch = tree
        .select(["n", "values"])
        .unwrap()
        .batches(2)
        .unwrap()
        .nth(1)
        .unwrap()
        .unwrap();

    assert_eq!(batch.entry_start(), 2);
    assert_eq!(batch.entry_count(), 2);
    assert_eq!(
        batch.column::<i32>("n").unwrap().iter().collect::<Vec<_>>(),
        vec![3, 2]
    );
    assert_eq!(
        batch
            .column_slice::<f32>("values")
            .unwrap()
            .iter()
            .map(|row| row.iter().collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        vec![vec![20.25, 21.25, 22.25], vec![30.25, 31.25]]
    );
}

#[test]
fn batch_column_reports_missing_paths_and_schema_mismatches() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();
    let batch = tree
        .select(["n", "values"])
        .unwrap()
        .batches(2)
        .unwrap()
        .next()
        .unwrap()
        .unwrap();

    let missing = batch.column::<i32>("missing").unwrap_err();
    match missing {
        Error::MissingPath { path, .. } => assert_eq!(path, "missing"),
        other => panic!("unexpected error: {other:?}"),
    }

    let flat_on_jagged = batch.column::<f32>("values").unwrap_err();
    match flat_on_jagged {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected.to_string(), "f32");
            assert_eq!(found, FoundType::Primitive("Float_t[]".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let slice_on_flat = batch.column_slice::<i32>("n").unwrap_err();
    match slice_on_flat {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected.to_string(), "i32");
            assert_eq!(found, FoundType::Primitive("Int_t".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn batches_reject_zero_entries_per_batch() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let error = tree.select(["i"]).unwrap().batches(0).unwrap_err();

    match error {
        Error::Format { kind, .. } => {
            assert_eq!(
                kind,
                froot::FormatErrorKind::InvalidLength {
                    field: "Selection::batches entries_per_batch",
                    value: 0,
                }
            );
        }
        other => panic!("unexpected error: {other:?}"),
    }
}
