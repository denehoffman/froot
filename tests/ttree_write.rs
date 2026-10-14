use froot::io::MemorySource;
use froot::{ErrorKind, FileWriter, ReadOptions, RootFile, WriteOptions, WriteStage, WriterState};
use std::io::Cursor;
use std::{
    cell::Cell,
    io::{self, Seek, SeekFrom, Write},
    rc::Rc,
};

#[derive(Default)]
struct Controls {
    limit: Cell<Option<u64>>,
    flush_fails: Cell<bool>,
    seek_fails: Cell<bool>,
    writes: Cell<usize>,
    flushes: Cell<usize>,
    seeks: Cell<usize>,
}
struct Destination {
    bytes: Cursor<Vec<u8>>,
    controls: Rc<Controls>,
}
impl Destination {
    fn new(controls: &Rc<Controls>) -> Self {
        Self {
            bytes: Cursor::new(Vec::new()),
            controls: controls.clone(),
        }
    }
}
impl Write for Destination {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.controls.writes.set(self.controls.writes.get() + 1);
        let available = self.controls.limit.get().map_or(bytes.len(), |limit| {
            limit.saturating_sub(self.bytes.position()) as usize
        });
        if available == 0 {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "controlled partial write",
            ));
        }
        self.bytes.write(&bytes[..bytes.len().min(available)])
    }
    fn flush(&mut self) -> io::Result<()> {
        self.controls.flushes.set(self.controls.flushes.get() + 1);
        if self.controls.flush_fails.get() {
            Err(io::Error::other("controlled flush failure"))
        } else {
            Ok(())
        }
    }
}
impl Seek for Destination {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.controls.seeks.set(self.controls.seeks.get() + 1);
        if self.controls.seek_fails.get() {
            Err(io::Error::other("controlled seek failure"))
        } else {
            self.bytes.seek(from)
        }
    }
}

#[test]
fn append_owned_i32_columns_and_finish_a_self_contained_tree() {
    let mut writer = FileWriter::new(
        Cursor::new(Vec::<u8>::new()),
        b"events",
        b"value.I",
        WriteOptions::new(100_000, 7).unwrap(),
    )
    .unwrap();
    writer.append(&[]).unwrap();
    let mut input = vec![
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
    writer.append(&input[..5]).unwrap();
    writer.append(&input[5..]).unwrap();
    input.fill(99); // Successful append retains no caller borrow or input storage.
    let finished = writer.finish().unwrap();
    assert_eq!(finished.entries, 19);
    assert_eq!(finished.schema.dataset_name(), b"events");
    assert_eq!(finished.file_version, 64004);
    let bytes = finished.destination.into_inner();
    assert_eq!(finished.extent, bytes.len() as u64);
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let batches = plan
        .reader(0..19, 6, 24)
        .unwrap()
        .batches()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let actual: Vec<_> = batches
        .iter()
        .flat_map(|b| b.column(&field).unwrap().as_i32().unwrap().iter().copied())
        .collect();
    assert_eq!(
        actual,
        [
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
            16
        ]
    );
}

#[test]
fn nonempty_and_invalid_targets_return_destinations_without_format_writes() {
    let mut destination = Cursor::new(vec![7, 8, 9]);
    destination.set_position(1);
    let error = FileWriter::new(
        destination,
        b"events",
        b"value.I",
        WriteOptions::new(100_000, 7).unwrap(),
    )
    .err()
    .unwrap();
    assert_eq!(error.error.kind, ErrorKind::InvalidRequest);
    assert_eq!(error.destination.get_ref(), &[7, 8, 9]);
    assert_eq!(error.destination.position(), 1);
    assert_eq!(error.progress.stage, WriteStage::Untouched);
    let error = FileWriter::new(
        Cursor::new(Vec::<u8>::new()),
        b"",
        b"value.I",
        WriteOptions::new(100_000, 7).unwrap(),
    )
    .err()
    .unwrap();
    assert!(error.destination.into_inner().is_empty());
}

#[test]
fn borrowed_empty_finish_abort_and_drop_have_explicit_lifecycles() {
    let mut destination = Cursor::new(Vec::<u8>::new());
    let writer = FileWriter::new(
        &mut destination,
        b"empty",
        b"x",
        WriteOptions::new(100_000, 7).unwrap(),
    )
    .unwrap();
    let finished = writer.finish().unwrap();
    assert_eq!(finished.entries, 0);
    assert_eq!(finished.progress.stage, WriteStage::Flushed);
    let file = RootFile::from_source(
        MemorySource::new(finished.destination.get_ref().as_slice()),
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"empty").unwrap().unwrap())
        .unwrap();
    assert_eq!(tree.entries(), 0);
    drop(tree);
    drop(keys);
    drop(file);

    let mut incomplete = Cursor::new(Vec::<u8>::new());
    let mut writer = FileWriter::new(
        &mut incomplete,
        b"events",
        b"x",
        WriteOptions::new(100_000, 7).unwrap(),
    )
    .unwrap();
    writer.append(&[1, 2, 3]).unwrap();
    writer.flush().unwrap();
    assert_eq!(writer.state(), WriterState::Open);
    let aborted = writer.abort().unwrap();
    assert_eq!(aborted.progress.stage, WriteStage::Incomplete);
    assert_eq!(aborted.progress.accepted_entries, 3);
    assert!(
        RootFile::from_source(
            MemorySource::new(aborted.destination.get_ref().as_slice()),
            ReadOptions::with_budget(100_000).unwrap()
        )
        .is_err()
    );
    let mut unfinished = Cursor::new(Vec::<u8>::new());
    let writer = FileWriter::new(
        &mut unfinished,
        b"events",
        b"x",
        WriteOptions::new(100_000, 7).unwrap(),
    )
    .unwrap();
    drop(writer);
    assert!(
        RootFile::from_source(
            MemorySource::new(unfinished.get_ref().as_slice()),
            ReadOptions::with_budget(100_000).unwrap()
        )
        .is_err()
    );
}

#[test]
fn preflight_resource_refusal_preserves_open_and_finish_workspace_is_known() {
    let mut writer = FileWriter::new(
        Cursor::new(Vec::<u8>::new()),
        b"events",
        b"x",
        WriteOptions::new(100_000, 2).unwrap(),
    )
    .unwrap();
    let budget = writer.memory_budget();
    let live = writer.accounting().retained_bytes;
    assert!(writer.finish_workspace_bytes() > 0);
    budget.set_limit(live).unwrap();
    assert_eq!(
        writer.append(&[1, 2, 3]).err().unwrap().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(writer.state(), WriterState::Open);
    assert_eq!(writer.entries(), 0);
    assert_eq!(writer.accounting().retained_bytes, live);
    budget.set_limit(100_000).unwrap();
    writer.append(&[1, 2, 3]).unwrap();
    writer.flush().unwrap();
    // Finish streams metadata using already admitted workspace and indexes.
    // A reduction cannot revoke that reservation or existing buffers.
    budget.set_limit(1).unwrap();
    let finished = writer.finish().unwrap();
    assert_eq!(finished.entries, 3);
}

#[test]
fn partial_append_failure_is_terminal_and_returns_the_owned_destination() {
    let controls = Rc::new(Controls::default());
    let mut writer = FileWriter::new(
        Destination::new(&controls),
        b"events",
        b"value.I",
        WriteOptions::new(100_000, 7).unwrap(),
    )
    .unwrap();
    controls.limit.set(Some(230));
    let error = writer.append(&[1, 2, 3, 4, 5, 6, 7, 8]).err().unwrap();
    assert_eq!(error.kind, ErrorKind::Io);
    assert_eq!(error.progress().unwrap().accepted_entries, 7);
    assert_eq!(error.schema().unwrap().dataset_name(), b"events");
    assert_eq!(writer.state(), WriterState::Failed);
    let writes = controls.writes.get();
    let seeks = controls.seeks.get();
    let flushes = controls.flushes.get();
    assert_eq!(writer.append(&[9]).err().unwrap().context, error.context);
    assert!(writer.flush().is_err());
    let failed = writer.finish().err().unwrap();
    assert_eq!(failed.error.context, error.context);
    assert_eq!(failed.progress.stage, WriteStage::Incomplete);
    assert_eq!(failed.progress.extent, None);
    assert_eq!(failed.destination.bytes.get_ref().len(), 230);
    assert_eq!(controls.writes.get(), writes);
    assert_eq!(controls.seeks.get(), seeks);
    assert_eq!(controls.flushes.get(), flushes);
    assert_eq!(
        error
            .schema()
            .unwrap()
            .field_named(b"value.I")
            .unwrap()
            .unwrap()
            .name(),
        b"value.I"
    );
}

#[test]
fn finalization_and_flush_failures_return_borrowed_destinations_with_progress() {
    let controls = Rc::new(Controls::default());
    let mut destination = Destination::new(&controls);
    let mut writer = FileWriter::new(
        &mut destination,
        b"events",
        b"x",
        WriteOptions::new(100_000, 7).unwrap(),
    )
    .unwrap();
    writer.append(&[1, 2, 3]).unwrap();
    controls.seek_fails.set(true);
    let failure = writer.finish().err().unwrap();
    assert_eq!(failure.error.kind, ErrorKind::Io);
    assert_eq!(failure.progress.stage, WriteStage::Incomplete);
    assert!(!failure.destination.bytes.get_ref().is_empty());
    controls.seek_fails.set(false);

    let controls = Rc::new(Controls::default());
    let mut destination = Destination::new(&controls);
    let mut writer = FileWriter::new(
        &mut destination,
        b"events",
        b"x",
        WriteOptions::new(100_000, 7).unwrap(),
    )
    .unwrap();
    writer.append(&[1, 2, 3]).unwrap();
    controls.flush_fails.set(true);
    let failure = writer.finish().err().unwrap();
    assert_eq!(failure.progress.stage, WriteStage::Finalized);
    assert_eq!(failure.progress.accepted_entries, 3);
    assert_eq!(
        failure.progress.extent,
        Some(failure.destination.bytes.get_ref().len() as u64)
    );
    let file = RootFile::from_source(
        MemorySource::new(failure.destination.bytes.get_ref().as_slice()),
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    assert_eq!(file.keys().count(), 1);
}

#[test]
fn constructor_failures_and_failed_abort_preserve_the_destination_and_cause() {
    let controls = Rc::new(Controls::default());
    controls.seek_fails.set(true);
    let failed = FileWriter::new(
        Destination::new(&controls),
        b"events",
        b"x",
        WriteOptions::new(100_000, 7).unwrap(),
    )
    .err()
    .unwrap();
    assert_eq!(failed.progress.stage, WriteStage::Untouched);
    assert!(failed.destination.bytes.get_ref().is_empty());
    assert_eq!(controls.writes.get(), 0);
    controls.seek_fails.set(false);
    controls.limit.set(Some(20));
    let failed = FileWriter::new(
        Destination::new(&controls),
        b"events",
        b"x",
        WriteOptions::new(100_000, 7).unwrap(),
    )
    .err()
    .unwrap();
    assert_eq!(failed.progress.stage, WriteStage::Incomplete);
    assert_eq!(failed.destination.bytes.get_ref().len(), 20);
    assert_eq!(failed.error.schema().unwrap().dataset_name(), b"events");

    let controls = Rc::new(Controls::default());
    let mut writer = FileWriter::new(
        Destination::new(&controls),
        b"events",
        b"x",
        WriteOptions::new(100_000, 7).unwrap(),
    )
    .unwrap();
    writer.append(&[1, 2, 3]).unwrap();
    controls.flush_fails.set(true);
    let original = writer.flush().err().unwrap();
    let writes = controls.writes.get();
    let flushes = controls.flushes.get();
    let seeks = controls.seeks.get();
    let aborted = writer.abort().err().unwrap();
    assert_eq!(aborted.error.context, original.context);
    assert_eq!(aborted.progress.stage, WriteStage::Incomplete);
    assert!(!aborted.destination.bytes.get_ref().is_empty());
    assert_eq!(controls.writes.get(), writes);
    assert_eq!(controls.flushes.get(), flushes);
    assert_eq!(controls.seeks.get(), seeks);
    use std::error::Error;
    let cause = aborted
        .error
        .source()
        .unwrap()
        .source()
        .unwrap()
        .downcast_ref::<io::Error>()
        .unwrap();
    assert_eq!(cause.to_string(), "controlled flush failure");
}

#[test]
fn extended_literal_names_and_explicit_flush_preserve_all_entries() {
    let mut tree_name = vec![b't'; 300];
    tree_name[1] = 0xff;
    let mut field_name = vec![b'x'; 260];
    field_name[2] = b'.';
    let mut writer = FileWriter::new(
        Cursor::new(Vec::<u8>::new()),
        &tree_name,
        &field_name,
        WriteOptions::new(100_000, 7).unwrap(),
    )
    .unwrap();
    writer.append(&[1, 2, 3]).unwrap();
    writer.flush().unwrap();
    writer.append(&[4, 5]).unwrap();
    let finished = writer.finish().unwrap();
    let file = RootFile::from_source(
        MemorySource::new(finished.destination.into_inner()),
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(&tree_name).unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(&field_name).unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    assert_eq!(plan.explain().basket_count, 2);
    let batch = plan
        .reader(0..5, 5, 20)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(
        batch.column(&field).unwrap().as_i32().unwrap(),
        &[1, 2, 3, 4, 5]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn automatic_writer_budget_uses_the_shared_file_owner_policy() {
    let writer = FileWriter::new(
        Cursor::new(Vec::<u8>::new()),
        b"events",
        b"x",
        WriteOptions::automatic(7).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        writer.memory_budget().basis(),
        froot::BudgetBasis::Automatic(_)
    ));
    assert!(writer.accounting().limit_bytes <= 8_000_000_000);
    writer.finish().unwrap();
}
