use std::path::PathBuf;

use froot::{Error, File, FoundType, Result as FrootResult};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("data")
        .join(name)
}

fn long_label() -> String {
    "L".repeat(300)
}

fn expected_labels() -> Vec<String> {
    vec![
        String::new(),
        "alpha".to_owned(),
        long_label(),
        "omega value".to_owned(),
    ]
}

#[test]
fn reads_string_branch_metadata_and_iterates_values() {
    let file = File::open(fixture_path("strings.root")).unwrap();
    let tree = file.tree("Events").unwrap();

    assert_eq!(tree.entry_count(), 4);

    let label = tree.branch("label").unwrap();
    assert_eq!(label.path(), "Events/label");
    assert_eq!(label.title(), "label/C");
    assert_eq!(label.leaf_class_name(), "TLeafC");
    assert_eq!(label.type_name(), "Char_t");
    assert_eq!(label.fixed_len(), None);
    assert_eq!(label.counter_name(), None);

    let labels = label
        .iter::<String>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(labels, expected_labels());
}

#[test]
fn selects_string_entries_and_decodes_values_by_name() {
    let file = File::open(fixture_path("strings.root")).unwrap();
    let tree = file.tree("Events").unwrap();

    let entries = tree
        .select(["id", "label"])
        .unwrap()
        .skip(1)
        .take(2)
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].entry_index(), 1);
    assert_eq!(entries[0].get::<i32>("id").unwrap(), 1);
    assert_eq!(entries[0].get::<String>("label").unwrap(), "alpha");

    assert_eq!(entries[1].entry_index(), 2);
    assert_eq!(entries[1].get::<i32>("id").unwrap(), 2);
    assert_eq!(entries[1].get::<String>("label").unwrap(), long_label());
}

#[test]
fn batches_string_columns_as_borrowed_strs() {
    let file = File::open(fixture_path("strings.root")).unwrap();
    let tree = file.tree("Events").unwrap();
    let long_label = long_label();

    let mut batches = tree.select(["id", "label"]).unwrap().batches(3).unwrap();

    let first = batches.next().unwrap().unwrap();
    assert_eq!(first.entry_start(), 0);
    assert_eq!(first.entry_count(), 3);
    assert_eq!(
        first
            .column::<i32>("id")
            .unwrap()
            .iter()
            .collect::<Vec<_>>(),
        vec![0, 1, 2]
    );

    let labels = first.column_str("label").unwrap();
    assert_eq!(labels.len(), 3);
    assert_eq!(labels.get(0), Some(""));
    assert_eq!(labels.get(1), Some("alpha"));
    assert_eq!(labels.get(2), Some(long_label.as_str()));
    assert_eq!(
        labels.iter().collect::<Vec<_>>(),
        vec!["", "alpha", long_label.as_str()]
    );

    let second = batches.next().unwrap().unwrap();
    assert_eq!(second.entry_start(), 3);
    assert_eq!(second.entry_count(), 1);
    assert_eq!(
        second
            .column_str("label")
            .unwrap()
            .iter()
            .collect::<Vec<_>>(),
        vec!["omega value"]
    );
    assert!(batches.next().is_none());
}

#[test]
fn string_access_reports_schema_mismatches() {
    let file = File::open(fixture_path("strings.root")).unwrap();
    let tree = file.tree("Events").unwrap();

    let entry = tree.select(["label"]).unwrap().next().unwrap().unwrap();
    let mismatch = entry.get::<i32>("label").unwrap_err();
    match mismatch {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected.to_string(), "i32");
            assert_eq!(found, FoundType::Description("ROOT string".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let batch = tree
        .select(["label"])
        .unwrap()
        .batches(2)
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let batch_mismatch = batch.column::<i32>("label").unwrap_err();
    match batch_mismatch {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected.to_string(), "i32");
            assert_eq!(found, FoundType::Description("ROOT string".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}
