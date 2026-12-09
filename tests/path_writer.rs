#![cfg(target_os = "linux")]

use froot::{
    CancellationToken, DatasetHandle, Durability, ErrorKind, FieldValues, MultiFileWriter,
    PathWriteOptions, PathWriter, PrimitiveSlice, PrimitiveType, RNTupleFieldTarget, RNTupleInput,
    RNTupleWriteField, RNTupleWriteTarget, ReadOptions, ReplacePolicy, RootFile, WriteOptions,
    WriteStage, WriterInput,
};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Barrier,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "froot-path-test-{}-{}",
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
    WriteOptions::new(1_000_000, 3).unwrap()
}

fn stage_values(writer: &mut PathWriter, values: &[i32]) -> DatasetHandle {
    let tree = writer
        .add_scalar_tree(&writer.root(), b"events", b"value.I", PrimitiveType::I32)
        .unwrap();
    writer
        .append_input(
            &tree,
            WriterInput::Scalars {
                branch: b"value.I",
                values: PrimitiveSlice::I32(values),
            },
        )
        .unwrap();
    tree
}

fn read_values(path: &Path) -> Vec<i32> {
    let file = RootFile::open(path, ReadOptions::with_budget(1_000_000).unwrap()).unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let tree = file.open_tree(&key).unwrap();
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..tree.entries(), 64, 256).unwrap();
    let mut values = Vec::new();
    while let Some(batch) = reader.try_next_batch().unwrap() {
        values.extend_from_slice(batch.column(&field).unwrap().as_i32().unwrap());
    }
    values
}

#[test]
fn mixed_path_publication_requires_a_successful_common_finish() {
    let directory = TestDirectory::new();
    let fields = [RNTupleWriteField::Native(RNTupleFieldTarget {
        name: b"value",
        primitive: PrimitiveType::I32,
        dimensions: &[],
    })];
    for cancel in [false, true] {
        let path = directory.0.join(if cancel {
            "cancelled.root"
        } else {
            "mixed.root"
        });
        let token = CancellationToken::new();
        let mut writer =
            PathWriter::create(&path, options().with_cancellation(token.clone())).unwrap();
        let tree = stage_values(&mut writer, &[3, 5]);
        let rntuple = writer
            .add_rntuple(
                &writer.root(),
                b"modern",
                RNTupleWriteTarget {
                    fields: &fields,
                    page_entries: 2,
                    cluster_entries: 3,
                    registry: None,
                },
            )
            .unwrap();
        writer
            .append_rntuple(
                &rntuple,
                &[RNTupleInput::Native(FieldValues::Scalar(
                    PrimitiveSlice::I32(&[7, 11]),
                ))],
            )
            .unwrap();
        writer
            .create_rntuple_attribute_set(&rntuple, b"quality", &fields)
            .unwrap();
        writer
            .append_rntuple_attribute(
                &rntuple,
                b"quality",
                0,
                2,
                &[RNTupleInput::Native(FieldValues::Scalar(
                    PrimitiveSlice::I32(&[42]),
                ))],
            )
            .unwrap();
        writer.flush().unwrap();
        assert!(!path.exists());
        let budget = writer.memory_budget();
        budget.set_limit(budget.snapshot().retained_bytes).unwrap();
        if cancel {
            token.cancel();
            let error = writer.finish().err().unwrap();
            assert_eq!(error.error.kind, ErrorKind::Cancelled);
            assert!(!path.exists());
        } else {
            let receipt = writer.finish().unwrap();
            assert_eq!(receipt.entries(&tree).unwrap(), 2);
            assert_eq!(receipt.rntuple_entries(&rntuple).unwrap(), 2);
            assert_eq!(read_values(&path), [3, 5]);
            let file = RootFile::open(path, ReadOptions::with_budget(200_000).unwrap()).unwrap();
            let keys = file.key_catalog();
            let ntuple = file
                .open_rntuple(&keys.key_latest(b"modern").unwrap().unwrap())
                .unwrap();
            assert_eq!(ntuple.entries(), 2);
            assert!(keys.key_latest(b"quality").unwrap().is_none());
            let set = ntuple.open_attribute_set("quality").unwrap().unwrap();
            let batch = set
                .reader(0..1, 1, 4096)
                .unwrap()
                .try_next_batch()
                .unwrap()
                .unwrap();
            assert_eq!(batch.range(0).unwrap(), 0..2);
            let records = batch.records();
            let value = records.field_named(b"value").unwrap().unwrap();
            assert_eq!(records.row(0).unwrap().i32(&value).unwrap(), 42);
        }
    }
}

#[test]
fn insufficient_path_workspace_leaves_the_directory_untouched() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    let error = PathWriter::create(&target, WriteOptions::new(4096, 3).unwrap())
        .err()
        .unwrap();
    assert_eq!(error.error.kind, ErrorKind::ResourceLimit);
    assert_eq!(error.progress.write.stage, WriteStage::Untouched);
    assert!(!error.progress.path_published());
    assert!(error.staging_path.is_none());
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 0);
}

#[test]
fn durable_finish_syncs_the_file_and_containing_directory() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    let mut writer =
        PathWriter::create(&target, options().with_durability(Durability::Published)).unwrap();
    let tree = stage_values(&mut writer, &[2, 3, 5]);
    writer.flush().unwrap();
    assert!(!target.exists());

    let receipt = writer.finish().unwrap();
    assert_eq!(receipt.progress.write.stage, WriteStage::FileSynced);
    assert!(receipt.progress.path_published());
    assert!(receipt.progress.directory_synced());
    assert_eq!(receipt.entries(&tree).unwrap(), 3);
    assert_eq!(read_values(&target), [2, 3, 5]);
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn supplied_file_sync_returns_the_written_file() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .unwrap();
    let mut writer = MultiFileWriter::new_with_sync(
        file,
        options().with_durability(Durability::FileSync),
        |file| file.sync_all(),
    )
    .unwrap();
    let tree = writer
        .add_scalar_tree(&writer.root(), b"events", b"value.I", PrimitiveType::I32)
        .unwrap();
    writer
        .append_scalars(&tree, PrimitiveSlice::I32(&[2, 3, 5]))
        .unwrap();
    let receipt = writer.finish().unwrap();
    assert_eq!(receipt.progress.stage, WriteStage::FileSynced);
    assert_eq!(
        receipt.destination.metadata().unwrap().len(),
        receipt.extent
    );
    assert_eq!(read_values(&target), [2, 3, 5]);
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn finish_refuses_a_target_created_after_the_writer_opens() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    let mut writer = PathWriter::create(&target, options()).unwrap();
    let tree = writer
        .add_scalar_tree(&writer.root(), b"events", b"value", PrimitiveType::I32)
        .unwrap();
    writer
        .append_scalars(&tree, PrimitiveSlice::I32(&[2, 3, 5]))
        .unwrap();
    writer.flush().unwrap();
    assert!(!target.exists());

    let other_path = target.clone();
    std::thread::spawn(move || fs::write(other_path, b"winner").unwrap())
        .join()
        .unwrap();
    let error = writer.finish().err().unwrap();
    assert_eq!(error.progress.write.stage, WriteStage::Flushed);
    assert_eq!(error.progress.write.accepted_entries, 3);
    assert!(!error.progress.path_published());
    let cause = std::error::Error::source(&**error.error)
        .unwrap()
        .downcast_ref::<io::Error>()
        .unwrap();
    assert_eq!(cause.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(target).unwrap(), b"winner");
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn exclusive_create_and_publication_race_has_one_winner() {
    let directory = TestDirectory::new();
    for index in 0..12 {
        let path = directory.0.join(format!("{index}.root"));
        let mut writer = PathWriter::create(&path, options()).unwrap();
        stage_values(&mut writer, &[2, 3, 5]);
        let gate = Barrier::new(2);
        let (finish, competitor) = std::thread::scope(|scope| {
            let handle = scope.spawn(|| {
                gate.wait();
                let mut candidate = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)?;
                candidate.write_all(b"winner")
            });
            gate.wait();
            (writer.finish(), handle.join().unwrap())
        });
        match (finish, competitor) {
            (Ok(finished), Err(error)) => {
                assert!(finished.progress.path_published());
                assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
                assert_eq!(read_values(&path), [2, 3, 5]);
            }
            (Err(error), Ok(())) => {
                assert!(!error.progress.path_published());
                assert_eq!(error.progress.write.stage, WriteStage::Flushed);
                assert_eq!(fs::read(path).unwrap(), b"winner");
            }
            _ => panic!("expected exactly one successful publisher"),
        }
    }
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 12);
}

#[test]
fn replacement_readers_see_complete_old_or_new_files() {
    let directory = TestDirectory::new();
    let path = directory.0.join("events.root");
    let mut writer = PathWriter::create(&path, options()).unwrap();
    stage_values(&mut writer, &[10]);
    writer.finish().unwrap();
    let mut old = fs::File::open(&path).unwrap();
    let original = fs::read(&path).unwrap();
    assert_eq!(read_values(&path), [10]);

    let ready = Barrier::new(2);
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let observer = scope.spawn(|| {
            ready.wait();
            while !done.load(Ordering::Acquire) {
                let values = read_values(&path);
                assert!(values == [10] || values == [20, 30]);
            }
            assert_eq!(read_values(&path), [20, 30]);
        });
        ready.wait();
        let publish = || {
            for index in 0..12 {
                let options = PathWriteOptions::new(options())
                    .with_replace_policy(ReplacePolicy::ReplaceExisting);
                let mut replacement = PathWriter::create(&path, options)?;
                let values: &[i32] = if index % 2 == 0 { &[10] } else { &[20, 30] };
                stage_values(&mut replacement, values);
                replacement.finish()?;
            }
            Ok::<_, froot::PathWriteError>(())
        };
        let result = std::panic::catch_unwind(publish);
        done.store(true, Ordering::Release);
        result.unwrap().unwrap();
        observer.join().unwrap();
    });
    let mut old_bytes = Vec::new();
    old.read_to_end(&mut old_bytes).unwrap();
    assert_eq!(old_bytes, original);
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn drop_and_abort_preserve_the_target_and_clean_only_owned_staging() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    let other = directory.0.join("unrelated.root");
    fs::write(&target, b"existing target").unwrap();
    fs::write(&other, b"unrelated file").unwrap();
    let replacement =
        || PathWriteOptions::new(options()).with_replace_policy(ReplacePolicy::ReplaceExisting);

    let mut dropped = PathWriter::create(&target, replacement()).unwrap();
    stage_values(&mut dropped, &[55]);
    dropped.flush().unwrap();
    drop(dropped);
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 2);

    let mut aborted = PathWriter::create(&target, replacement()).unwrap();
    stage_values(&mut aborted, &[55]);
    let receipt = aborted.abort().unwrap();
    assert!(!receipt.progress.path_published());
    assert_eq!(receipt.progress.write.stage, WriteStage::Incomplete);
    assert!(receipt.staging_path.is_none());
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 2);

    let retained = PathWriter::create(&target, replacement().with_retained_staging())
        .unwrap()
        .abort()
        .unwrap();
    let staging = retained.staging_path.unwrap();
    assert_eq!(staging.parent(), target.parent());
    assert_ne!(staging, target);
    assert!(fs::metadata(staging).unwrap().is_file());
    assert_eq!(fs::read(&target).unwrap(), b"existing target");
    assert_eq!(fs::read(other).unwrap(), b"unrelated file");
}

#[test]
fn root_readback_outputs_are_published_by_both_policies() {
    const VALUES: &[i32] = &[
        0,
        -1,
        1,
        i32::MIN,
        i32::MAX,
        42,
        -42,
        100,
        -100,
        7,
        8,
        9,
        10,
        11,
        12,
        13,
        14,
        15,
        16,
    ];
    let directory = TestDirectory::new();
    let externally_verified = std::env::var_os("FROOT_PATH_WRITER_OUTPUT").map(PathBuf::from);
    let output = externally_verified.as_deref().unwrap_or(&directory.0);
    for (name, policy, durability, values) in [
        (
            "created.root",
            ReplacePolicy::RefuseExisting,
            Durability::FileSync,
            &VALUES[..6],
        ),
        (
            "replacement.root",
            ReplacePolicy::ReplaceExisting,
            Durability::Published,
            VALUES,
        ),
    ] {
        let target = output.join(name);
        if policy == ReplacePolicy::ReplaceExisting {
            fs::write(&target, b"old contents").unwrap();
        }
        let mut writer = PathWriter::create(
            &target,
            PathWriteOptions::new(options().with_durability(durability))
                .with_replace_policy(policy),
        )
        .unwrap();
        let tree = stage_values(&mut writer, values);
        let receipt = writer.finish().unwrap();
        assert!(receipt.progress.path_published());
        assert_eq!(receipt.progress.write.stage, WriteStage::FileSynced);
        assert_eq!(
            receipt.progress.directory_synced(),
            durability == Durability::Published
        );
        assert_eq!(receipt.entries(&tree).unwrap(), values.len() as u64);
        assert_eq!(receipt.extent(), fs::metadata(&target).unwrap().len());
        assert_eq!(receipt.file_version(), 64004);
        assert_eq!(read_values(&target), values);
    }
    assert_eq!(fs::read_dir(output).unwrap().count(), 2);
}
