use std::fs::File as FsFile;
use std::path::PathBuf;

use froot::{Error, ExpectedType, File, FoundType};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("data")
        .join(name)
}

#[test]
fn reads_root_directory_metadata_and_immediate_children() {
    let file = File::open(fixture_path("directories_keys.root")).unwrap();

    let root = file.root_dir().unwrap();
    assert_eq!(root.path(), "/");
    assert_eq!(root.name(), "/");

    let keys = root.keys().unwrap();
    let observed: Vec<_> = keys
        .iter()
        .map(|key| {
            (
                key.path().to_owned(),
                key.name().to_owned(),
                key.class_name().to_owned(),
                key.cycle(),
            )
        })
        .collect();
    assert_eq!(
        observed,
        vec![
            ("top".to_owned(), "top".to_owned(), "TNamed".to_owned(), 1),
            (
                "dir".to_owned(),
                "dir".to_owned(),
                "TDirectoryFile".to_owned(),
                1,
            ),
        ]
    );

    let directories = root.directories().unwrap();
    assert_eq!(directories.len(), 1);
    assert_eq!(directories[0].path(), "dir");
    assert_eq!(directories[0].name(), "dir");
}

#[test]
fn navigates_nested_directories_and_relative_keys() {
    let file = File::open(fixture_path("directories_keys.root")).unwrap();

    let dir = file.directory("dir").unwrap();
    assert_eq!(dir.path(), "dir");
    assert_eq!(dir.name(), "dir");

    let inside = dir.key("inside").unwrap();
    assert_eq!(inside.path(), "dir/inside");
    assert_eq!(inside.title(), "inside dir");

    let latest = dir.key("dup").unwrap();
    let first = dir.key("dup;1").unwrap();
    assert_eq!(latest.path(), "dir/dup");
    assert_eq!(latest.title(), "second nested cycle");
    assert_eq!(latest.cycle(), 2);
    assert_eq!(first.title(), "first nested cycle");
    assert_eq!(first.cycle(), 1);

    let sub = dir.directory("sub").unwrap();
    assert_eq!(sub.path(), "dir/sub");
    assert_eq!(sub.name(), "sub");

    let deep = dir.key("sub/deep").unwrap();
    assert_eq!(deep.path(), "dir/sub/deep");
    assert_eq!(deep.title(), "deep value");

    let deep_latest = dir.key("sub/dup").unwrap();
    let deep_first = dir.key("sub/dup;1").unwrap();
    assert_eq!(deep_latest.title(), "deep second cycle");
    assert_eq!(deep_latest.cycle(), 2);
    assert_eq!(deep_first.title(), "deep first cycle");
    assert_eq!(deep_first.cycle(), 1);

    let subdirs = dir.directories().unwrap();
    assert_eq!(subdirs.len(), 1);
    assert_eq!(subdirs[0].path(), "dir/sub");
    assert!(sub.directory("/").is_ok());
    assert_eq!(sub.directory("/").unwrap().path(), "dir/sub");
}

#[test]
fn reads_relative_objects_and_trees_from_directories() {
    let file = File::open(fixture_path("directories_keys.root")).unwrap();
    let dir = file.directory("dir").unwrap();

    let inside = dir.read::<froot::Object>("inside").unwrap();
    assert_eq!(inside.class_name(), "TNamed");
    assert_eq!(inside.name(), "inside");
    assert_eq!(inside.title(), "inside dir");

    let deep = dir.read::<froot::Object>("sub/deep").unwrap();
    assert_eq!(deep.class_name(), "TNamed");
    assert_eq!(deep.name(), "deep");
    assert_eq!(deep.title(), "deep value");

    let sub_object = dir.read::<froot::Object>("sub").unwrap();
    assert_eq!(sub_object.class_name(), "TDirectoryFile");
    let sub_directory = sub_object.as_directory().expect("directory object");
    assert_eq!(sub_directory.path(), "dir/sub");
    assert_eq!(sub_directory.name(), "sub");
    assert_eq!(sub_directory.title(), "subdir title");

    let flat_file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let root = flat_file.root_dir().unwrap();
    let object = root.read::<froot::Object>("Events").unwrap();
    assert_eq!(object.class_name(), "TTree");
    let object_tree = object.as_tree().expect("tree object");
    assert_eq!(object_tree.path(), "Events");
    assert_eq!(object_tree.entry_count(), 3);

    let tree = root.read::<froot::Tree>("Events").unwrap();
    assert_eq!(tree.path(), "Events");
    assert_eq!(tree.name(), "Events");
    assert_eq!(tree.entry_count(), 3);
    assert_eq!(tree.branch("arr").unwrap().fixed_len(), Some(2));
}

#[test]
fn directory_lookup_reports_missing_paths_and_type_mismatches() {
    let file = File::open(fixture_path("directories_keys.root")).unwrap();
    let root = file.root_dir().unwrap();

    let missing = root.directory("missing").unwrap_err();
    match missing {
        Error::MissingPath { path, .. } => assert_eq!(path, "missing"),
        other => panic!("unexpected error: {other:?}"),
    }

    let mismatch = root.directory("top").unwrap_err();
    match mismatch {
        Error::SchemaMismatch {
            expected,
            found,
            context,
        } => {
            assert_eq!(
                expected,
                ExpectedType::RootClass("TDirectoryFile".to_owned())
            );
            assert_eq!(found, FoundType::RootClass("TNamed".to_owned()));
            assert_eq!(context.object_path.as_deref(), Some("top"));
            assert_eq!(context.class_name.as_deref(), Some("TNamed"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let tree_mismatch = root.read::<froot::Tree>("top").unwrap_err();
    match tree_mismatch {
        Error::SchemaMismatch {
            expected,
            found,
            context,
        } => {
            assert_eq!(expected, ExpectedType::RootClass("TTree".to_owned()));
            assert_eq!(found, FoundType::RootClass("TNamed".to_owned()));
            assert_eq!(context.object_path.as_deref(), Some("top"));
            assert_eq!(context.class_name.as_deref(), Some("TNamed"));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn directory_navigation_works_from_reader_sources() {
    let reader = FsFile::open(fixture_path("directories_keys.root")).unwrap();
    let file = File::from_reader(reader).unwrap();

    let root = file.root_dir().unwrap();
    let dir = root.directory("dir").unwrap();
    let sub = file.directory("dir/sub").unwrap();

    assert_eq!(dir.path(), "dir");
    assert_eq!(sub.path(), "dir/sub");
    assert_eq!(sub.key("deep").unwrap().title(), "deep value");
    assert_eq!(file.directory("/").unwrap().path(), "/");
}
