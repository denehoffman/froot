use std::path::PathBuf;

use froot::{Error, File, FoundType, Result as FrootResult, UnsupportedKind};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("data")
        .join(name)
}

#[test]
fn selects_flat_entries_and_decodes_values_by_name() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.tree("Events").unwrap();

    let entries = tree
        .select(["i", "x", "arr"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].entry_index(), 0);
    assert_eq!(entries[0].get::<i32>("i").unwrap(), 1);
    assert_eq!(entries[0].get::<f32>("x").unwrap(), 0.5);
    assert_eq!(entries[0].get::<[i32; 2]>("arr").unwrap(), [0, 10]);

    assert_eq!(entries[2].entry_index(), 2);
    assert_eq!(entries[2].get::<i32>("i").unwrap(), 3);
    assert_eq!(entries[2].get::<f32>("x").unwrap(), 2.5);
    assert_eq!(entries[2].get::<[i32; 2]>("arr").unwrap(), [2, 12]);
}

#[test]
fn selection_supports_standard_iterator_adapters() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.tree("Events").unwrap();

    let entries = tree
        .select(["y", "arr"])
        .unwrap()
        .skip(1)
        .take(1)
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].entry_index(), 1);
    assert_eq!(entries[0].get::<f64>("y").unwrap(), 11.0);
    assert_eq!(entries[0].get::<[i32; 2]>("arr").unwrap(), [1, 11]);
}

#[test]
fn entry_get_reports_missing_paths_and_schema_mismatches() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.tree("Events").unwrap();
    let entry = tree.select(["x"]).unwrap().next().transpose().unwrap().unwrap();

    let missing = entry.get::<f32>("missing").unwrap_err();
    match missing {
        Error::MissingPath { path, .. } => assert_eq!(path, "missing"),
        other => panic!("unexpected error: {other:?}"),
    }

    let mismatch = entry.get::<f64>("x").unwrap_err();
    match mismatch {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected.to_string(), "f64");
            assert_eq!(found, FoundType::Primitive("Float_t".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn select_rejects_jagged_branches_for_now() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.tree("Events").unwrap();

    let error = tree.select(["values"]).unwrap_err();

    match error {
        Error::Unsupported { kind, .. } => {
            assert_eq!(
                kind,
                UnsupportedKind::Feature {
                    name: "jagged branches in selections",
                }
            );
        }
        other => panic!("unexpected error: {other:?}"),
    }
}
