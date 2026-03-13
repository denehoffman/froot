use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use froot::File;

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

fn output_path(stem: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("test-output");
    fs::create_dir_all(&directory).unwrap();

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    directory.join(format!("{stem}-{}-{id}.root", std::process::id()))
}

fn remove_if_exists(path: &Path) {
    if path.exists() {
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn creates_empty_root_file_that_reopens_cleanly() {
    let path = output_path("empty-write");
    remove_if_exists(&path);

    let file = File::create(&path).unwrap();
    assert_eq!(file.path(), Some(path.as_path()));
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
    assert_eq!(file.keys().unwrap().len(), 0);
    assert_eq!(file.root_dir().unwrap().keys().unwrap().len(), 0);
    assert!(fs::metadata(&path).unwrap().len() >= 100);
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    assert_eq!(reopened.path(), Some(path.as_path()));
    assert_eq!(reopened.keys().unwrap().len(), 0);
    assert_eq!(reopened.root_dir().unwrap().keys().unwrap().len(), 0);

    remove_if_exists(&path);
}

#[test]
fn create_truncates_existing_non_root_contents() {
    let path = output_path("truncate-write");
    remove_if_exists(&path);

    fs::write(&path, b"not a root file").unwrap();
    assert!(File::open(&path).is_err());

    let file = File::create(&path).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
    assert_eq!(file.keys().unwrap().len(), 0);
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    assert_eq!(reopened.keys().unwrap().len(), 0);
    assert!(fs::metadata(&path).unwrap().len() >= 100);

    remove_if_exists(&path);
}

#[test]
fn drop_keeps_empty_created_file_usable() {
    let path = output_path("drop-write");
    remove_if_exists(&path);

    {
        let file = File::create(&path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        assert_eq!(file.keys().unwrap().len(), 0);
    }

    let reopened = File::open(&path).unwrap();
    assert_eq!(reopened.keys().unwrap().len(), 0);
    assert_eq!(reopened.root_dir().unwrap().keys().unwrap().len(), 0);

    remove_if_exists(&path);
}

#[test]
fn close_finalizes_pending_empty_file_without_reads() {
    let path = output_path("close-write");
    remove_if_exists(&path);

    let file = File::create(&path).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
    file.close().unwrap();

    assert!(fs::metadata(&path).unwrap().len() >= 100);

    let reopened = File::open(&path).unwrap();
    assert_eq!(reopened.keys().unwrap().len(), 0);

    remove_if_exists(&path);
}
