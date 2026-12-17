use super::*;
use std::{
    fs,
    io::{Read, Seek},
    sync::atomic::{AtomicUsize, Ordering},
};

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "froot-path-private-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn options() -> WriteOptions {
    WriteOptions::new(1_000_000, 2).unwrap()
}

fn writer_with_rows(path: &Path, options: impl Into<PathWriteOptions>) -> PathWriter {
    let mut writer = PathWriter::create(path, options).unwrap();
    let dataset = writer
        .add_scalar_tree(&writer.root(), b"events", b"x", PrimitiveType::I32)
        .unwrap();
    writer
        .append_scalars(&dataset, PrimitiveSlice::I32(&[1, 2, 3]))
        .unwrap();
    writer
}

fn io_kind(error: &PathWriteError) -> io::ErrorKind {
    std::error::Error::source(&**error.error)
        .unwrap()
        .downcast_ref::<io::Error>()
        .unwrap()
        .kind()
}

#[test]
fn cancellation_after_file_sync_leaves_the_old_target_and_reports_completed_staging() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    fs::write(&target, b"old target").unwrap();
    let options = options()
        .with_durability(Durability::Published)
        .with_cancellation(crate::CancellationToken::new());
    let mut writer = writer_with_rows(
        &target,
        PathWriteOptions::new(options)
            .with_replace_policy(ReplacePolicy::ReplaceExisting)
            .with_retained_staging(),
    );
    writer.staging.faults.cancel_after_file_sync = true;

    let error = writer.finish().err().unwrap();
    assert_eq!(error.error.kind, ErrorKind::Cancelled);
    assert_eq!(error.progress.write.stage, WriteStage::FileSynced);
    assert!(!error.progress.path_published());
    assert!(!error.progress.directory_synced());
    assert_eq!(fs::read(&target).unwrap(), b"old target");
    assert!(error.staging_path.unwrap().exists());
}

#[test]
fn cancellation_during_publication_keeps_the_published_target_and_skips_directory_sync() {
    let directory = TestDirectory::new();
    let oracle_output = std::env::var_os("FROOT_CANCELLED_PATH_OUTPUT").map(PathBuf::from);
    let output = oracle_output.as_deref().unwrap_or(&directory.0);
    let target = output.join("cancelled_after_publish.root");
    let options = options()
        .with_durability(Durability::Published)
        .with_cancellation(crate::CancellationToken::new());
    let mut writer = PathWriter::create(&target, options).unwrap();
    let dataset = writer
        .add_scalar_tree(&writer.root(), b"events", b"value.I", PrimitiveType::I32)
        .unwrap();
    writer
        .append_scalars(&dataset, PrimitiveSlice::I32(&[0, -1, 1]))
        .unwrap();
    writer.staging.faults.cancel_after_publish = true;

    let error = writer.finish().err().unwrap();
    assert_eq!(error.error.kind, ErrorKind::Cancelled);
    assert_eq!(error.progress.write.stage, WriteStage::FileSynced);
    assert!(error.progress.path_published());
    assert!(!error.progress.directory_synced());
    assert!(error.staging_path.is_none());
    assert_eq!(fs::read_dir(output).unwrap().count(), 1);
    let file =
        crate::RootFile::open(target, crate::ReadOptions::with_budget(1_000_000).unwrap()).unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(tree.entries(), 3);
}

#[test]
fn file_sync_failure_leaves_completed_staging_and_preserves_the_existing_target() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    fs::write(&target, b"old published file").unwrap();
    let options = PathWriteOptions::new(options().with_durability(Durability::Published))
        .with_replace_policy(ReplacePolicy::ReplaceExisting)
        .with_retained_staging();
    let mut writer = writer_with_rows(&target, options);
    writer.staging.faults.file_sync = Some(io::ErrorKind::Other.into());
    writer.flush().unwrap();

    let error = writer.finish().err().unwrap();
    assert_eq!(io_kind(&error), io::ErrorKind::Other);
    assert_eq!(error.progress.write.stage, WriteStage::Flushed);
    assert_eq!(error.progress.write.accepted_entries, 3);
    assert!(!error.progress.path_published());
    assert!(!error.progress.directory_synced());
    assert_eq!(fs::read(target).unwrap(), b"old published file");
    let staging = error.staging_path.unwrap();
    assert_eq!(
        error.progress.write.extent,
        Some(fs::metadata(&staging).unwrap().len())
    );
    let file = crate::RootFile::open(staging, crate::ReadOptions::with_budget(1_000_000).unwrap())
        .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(tree.entries(), 3);
}

#[test]
fn failed_directory_sync_preserves_the_published_target_and_reports_cleanup() {
    for fail_cleanup in [false, true] {
        let directory = TestDirectory::new();
        let target = directory.0.join("events.root");
        let mut writer =
            writer_with_rows(&target, options().with_durability(Durability::Published));
        writer.staging.faults.directory_sync = Some(io::ErrorKind::Other.into());
        if fail_cleanup {
            writer.staging.faults.cleanup = Some(io::ErrorKind::PermissionDenied.into());
        }

        let error = writer.finish().err().unwrap();
        assert_eq!(io_kind(&error), io::ErrorKind::Other);
        assert_eq!(error.progress.write.stage, WriteStage::FileSynced);
        assert!(error.progress.path_published());
        assert!(!error.progress.directory_synced());
        assert_eq!(
            error.cleanup_error.map(|cause| cause.kind()),
            fail_cleanup.then_some(io::ErrorKind::PermissionDenied)
        );
        if let Some(staging) = error.staging_path {
            assert!(fail_cleanup);
            assert_eq!(fs::read(staging).unwrap(), fs::read(&target).unwrap());
        } else {
            assert!(!fail_cleanup);
        }
        let file =
            crate::RootFile::open(target, crate::ReadOptions::with_budget(1_000_000).unwrap())
                .unwrap();
        let keys = file.key_catalog();
        let tree = file
            .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        assert_eq!(tree.entries(), 3);
    }
}

#[test]
fn unsupported_publication_leaves_completed_staging_and_never_falls_back() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    fs::write(&target, b"earlier file").unwrap();
    let options = PathWriteOptions::new(options()).with_retained_staging();
    let mut writer = writer_with_rows(&target, options);
    writer.staging.faults.publish = Some(io::Error::new(
        io::ErrorKind::Unsupported,
        "atomic link unsupported",
    ));
    let error = writer.finish().err().unwrap();
    assert_eq!(error.error.kind, ErrorKind::Unsupported);
    assert_eq!(io_kind(&error), io::ErrorKind::Unsupported);
    assert_eq!(error.progress.write.stage, WriteStage::Flushed);
    assert!(!error.progress.path_published());
    assert_eq!(fs::read(target).unwrap(), b"earlier file");
    let staging = error.staging_path.unwrap();
    assert_eq!(
        error.progress.write.extent,
        Some(fs::metadata(&staging).unwrap().len())
    );
    let file = crate::RootFile::open(staging, crate::ReadOptions::with_budget(1_000_000).unwrap())
        .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(tree.entries(), 3);
}

#[test]
fn cleanup_failure_after_publication_reports_a_visible_finalized_file() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    let mut writer = writer_with_rows(&target, options().with_durability(Durability::Published));
    writer.staging.faults.cleanup = Some(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "cleanup denied",
    ));
    let error = writer.finish().err().unwrap();
    assert!(error.progress.path_published());
    assert_eq!(error.progress.write.stage, WriteStage::FileSynced);
    assert!(error.progress.directory_synced());
    assert_eq!(io_kind(&error), io::ErrorKind::PermissionDenied);
    let staging = error.staging_path.unwrap();
    assert_eq!(fs::read(&staging).unwrap(), fs::read(&target).unwrap());
    let file =
        crate::RootFile::open(target, crate::ReadOptions::with_budget(1_000_000).unwrap()).unwrap();
    assert!(
        file.root_directory()
            .key_latest(b"events")
            .unwrap()
            .is_some()
    );
}

#[test]
fn failed_publication_preserves_the_primary_and_cleanup_errors() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    fs::write(&target, b"earlier file").unwrap();
    let mut writer = writer_with_rows(&target, options());
    writer.staging.faults.cleanup = Some(io::ErrorKind::PermissionDenied.into());

    let error = writer.finish().err().unwrap();
    assert_eq!(io_kind(&error), io::ErrorKind::AlreadyExists);
    assert_eq!(
        error.cleanup_error.unwrap().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(error.progress.write.stage, WriteStage::Flushed);
    assert!(!error.progress.path_published());
    assert_eq!(fs::read(&target).unwrap(), b"earlier file");
    assert!(error.staging_path.unwrap().exists());
}

#[test]
fn abort_preserves_a_foreign_replacement_at_the_staging_name() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    let writer = writer_with_rows(&target, options());
    let staging = writer.staging.staging_path().unwrap();
    let displaced = directory.0.join("displaced-stage");
    fs::rename(&staging, &displaced).unwrap();
    fs::write(&staging, b"foreign staging candidate").unwrap();

    let error = writer.abort().unwrap_err();
    assert_eq!(io_kind(&error), io::ErrorKind::InvalidData);
    assert!(!error.progress.path_published());
    assert!(error.staging_path.is_none());
    assert_eq!(fs::read(staging).unwrap(), b"foreign staging candidate");
    assert!(displaced.exists());
    assert!(!target.exists());
}

#[test]
fn drop_unlinks_staging_without_finalizing_its_contents() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    let mut writer = writer_with_rows(&target, options());
    writer.flush().unwrap();
    let staging = writer.staging.staging_path().unwrap();
    let mut existing_reader = fs::File::open(&staging).unwrap();
    let mut before_drop = Vec::new();
    existing_reader.read_to_end(&mut before_drop).unwrap();
    assert!(!before_drop.is_empty());

    drop(writer);
    assert!(!staging.exists());
    assert!(!target.exists());
    existing_reader.rewind().unwrap();
    let mut after_drop = Vec::new();
    existing_reader.read_to_end(&mut after_drop).unwrap();
    assert_eq!(after_drop, before_drop);
}

#[test]
fn parent_replacement_cannot_redirect_publication_or_cleanup() {
    let directory = TestDirectory::new();
    let parent = directory.0.join("original-parent");
    fs::create_dir(&parent).unwrap();
    let target = parent.join("events.root");
    let writer = writer_with_rows(&target, options());
    let staging_name = writer
        .staging
        .staging_path()
        .unwrap()
        .file_name()
        .unwrap()
        .to_owned();
    let displaced = directory.0.join("moved-parent");
    fs::rename(&parent, &displaced).unwrap();
    fs::create_dir(&parent).unwrap();
    fs::write(parent.join(&staging_name), b"foreign").unwrap();

    let error = writer.finish().err().unwrap();
    assert_eq!(io_kind(&error), io::ErrorKind::InvalidData);
    assert_eq!(error.progress.write.stage, WriteStage::Flushed);
    assert!(!error.progress.path_published());
    assert_eq!(fs::read(parent.join(staging_name)).unwrap(), b"foreign");
    assert_eq!(fs::read_dir(displaced).unwrap().count(), 0);
    assert!(!target.exists());
}

#[test]
fn finalization_failure_never_publishes_a_partial_file() {
    use crate::{EncodeTarget, StringEncoding};
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    let mut writer = PathWriter::create(&target, options()).unwrap();
    let mut registry = EncoderRegistry::standard();
    registry
        .register_string(StringEncoding::TString, 20)
        .unwrap();
    writer
        .add_object(
            &writer.root(),
            b"unfilled",
            EncodeTarget::string(StringEncoding::TString),
            &registry,
        )
        .unwrap();
    let error = writer.finish().err().unwrap();
    assert_eq!(error.error.kind, ErrorKind::InvalidRequest);
    assert_eq!(error.progress.write.stage, WriteStage::Incomplete);
    assert!(!error.progress.path_published());
    assert!(!target.exists());
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 0);
}
