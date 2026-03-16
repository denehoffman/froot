use std::path::PathBuf;

use froot::{BranchKind, Error, File, FoundType, Result as FrootResult, StringKind};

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

fn assert_string_branch_metadata_and_iterates_values(
    fixture: &str,
    expected_title: &str,
    expected_branch_class: &str,
    expected_leaf_class: &str,
    expected_type_name: &str,
    expected_string_kind: StringKind,
) {
    let file = File::open(fixture_path(fixture)).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    assert_eq!(tree.entry_count(), 4);

    let label = tree.branch("label").unwrap();
    assert_eq!(label.path(), "Events/label");
    assert_eq!(label.title(), expected_title);
    assert_eq!(label.class_name(), expected_branch_class);
    assert_eq!(label.leaf_class_name(), expected_leaf_class);
    assert_eq!(label.type_name(), expected_type_name);
    assert_eq!(label.kind(), &BranchKind::String(expected_string_kind));
    assert_eq!(label.fixed_len(), None);
    assert_eq!(label.counter_name(), None);

    let labels = label
        .iter::<String>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(labels, expected_labels());
}

fn assert_selects_string_entries_and_decodes_values_by_name(fixture: &str) {
    let file = File::open(fixture_path(fixture)).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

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

fn assert_batches_string_columns_as_borrowed_strs(fixture: &str) {
    let file = File::open(fixture_path(fixture)).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();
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

fn assert_string_access_reports_schema_mismatches(fixture: &str) {
    let file = File::open(fixture_path(fixture)).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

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

#[test]
fn reads_cstring_branch_metadata_and_iterates_values() {
    assert_string_branch_metadata_and_iterates_values(
        "strings.root",
        "label/C",
        "TBranch",
        "TLeafC",
        "Char_t",
        StringKind::CString,
    );
}

#[test]
fn reads_tstring_branch_metadata_and_iterates_values() {
    assert_string_branch_metadata_and_iterates_values(
        "tstring.root",
        "label",
        "TBranchElement",
        "TLeafElement",
        "TString",
        StringKind::TString,
    );
}

#[test]
fn selects_cstring_entries_and_decodes_values_by_name() {
    assert_selects_string_entries_and_decodes_values_by_name("strings.root");
}

#[test]
fn selects_tstring_entries_and_decodes_values_by_name() {
    assert_selects_string_entries_and_decodes_values_by_name("tstring.root");
}

#[test]
fn batches_cstring_columns_as_borrowed_strs() {
    assert_batches_string_columns_as_borrowed_strs("strings.root");
}

#[test]
fn batches_tstring_columns_as_borrowed_strs() {
    assert_batches_string_columns_as_borrowed_strs("tstring.root");
}

#[test]
fn cstring_access_reports_schema_mismatches() {
    assert_string_access_reports_schema_mismatches("strings.root");
}

#[test]
fn tstring_access_reports_schema_mismatches() {
    assert_string_access_reports_schema_mismatches("tstring.root");
}
