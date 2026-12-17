use froot::io::{ByteSource, MemorySource};
use froot::{
    CancellationToken, CountedBranch, CountedTreeWriter, CountedValues, ErrorKind, FileWriter,
    PrimitiveSlice, PrimitiveType, ReadOptions, RootFile, WriteOptions, WriteStage, WriterState,
};
use std::{
    cell::Cell,
    io::{self, Cursor, Seek, SeekFrom, Write},
    rc::Rc,
};

struct CancelOnRead {
    source: MemorySource<&'static [u8]>,
    cancellation: CancellationToken,
    armed: Cell<bool>,
    calls: Cell<usize>,
}

impl ByteSource for CancelOnRead {
    fn len(&self) -> u64 {
        self.source.len()
    }

    fn read_exact_at(&self, offset: u64, output: &mut [u8]) -> io::Result<()> {
        self.calls.set(self.calls.get() + 1);
        self.source.read_exact_at(offset, output)?;
        if self.armed.replace(false) {
            self.cancellation.cancel();
        }
        Ok(())
    }
}

#[test]
fn cancellation_during_a_read_keeps_the_previous_batch_and_next_entry() {
    let cancellation = CancellationToken::new();
    let source = CancelOnRead {
        source: MemorySource::new(include_bytes!("fixtures/ttree_i32/events.root").as_slice()),
        cancellation: cancellation.clone(),
        armed: Cell::new(false),
        calls: Cell::new(0),
    };
    let file = RootFile::from_source(
        source,
        ReadOptions::with_budget(1_000_000)
            .unwrap()
            .with_cancellation(cancellation),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..tree.entries(), 2, 8).unwrap();
    let previous = reader.try_next_batch().unwrap().unwrap();
    let retained = file.accounting().retained_bytes;
    let calls = file.source().calls.get();
    file.source().armed.set(true);

    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Cancelled);
    assert_eq!(error.read_context.unwrap().entries, Some(2..4));
    assert_eq!(reader.next_entry(), 2);
    assert!(reader.try_next_batch().unwrap().is_none());
    assert_eq!(file.source().calls.get(), calls + 1);
    assert_eq!(file.accounting().retained_bytes, retained);
    assert_eq!(previous.entry_range(), 0..2);
    assert_eq!(previous.column(&field).unwrap().as_i32().unwrap(), [0, -1]);
}

#[test]
fn cancellation_during_an_rntuple_attribute_read_releases_reader_work() {
    let cancellation = CancellationToken::new();
    let source = CancelOnRead {
        source: MemorySource::new(include_bytes!("fixtures/rntuple_attributes/producer.root")),
        cancellation: cancellation.clone(),
        armed: Cell::new(false),
        calls: Cell::new(0),
    };
    let file = RootFile::from_source(
        source,
        ReadOptions::with_budget(196_608)
            .unwrap()
            .with_cancellation(cancellation),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let ntuple = file.open_rntuple(&key).unwrap();
    let set = ntuple.open_attribute_set("monitor").unwrap().unwrap();
    let mut reader = set.reader(0..2, 1, 4096).unwrap();
    let previous = reader.try_next_batch().unwrap().unwrap();
    let retained = file.accounting().retained_bytes;
    let calls = file.source().calls.get();
    file.source().armed.set(true);

    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Cancelled);
    assert_eq!(error.read_context.unwrap().entries, Some(1..2));
    assert_eq!(reader.next_entry(), 1);
    assert!(reader.try_next_batch().unwrap().is_none());
    assert_eq!(file.source().calls.get(), calls + 1);
    assert!(file.accounting().retained_bytes < retained);
    assert_eq!(previous.range(0).unwrap(), 0..0);
    let records = previous.records();
    let code = records.field_named(b"code").unwrap().unwrap();
    assert_eq!(records.row(0).unwrap().i32(&code).unwrap(), 100);
}

#[test]
fn cancellation_takes_precedence_over_rntuple_batch_pressure() {
    let cancellation = CancellationToken::new();
    let file = RootFile::from_source(
        MemorySource::new(include_bytes!("fixtures/rntuple_strings/producer.root")),
        ReadOptions::with_budget(64_000)
            .unwrap()
            .with_cancellation(cancellation.clone()),
    )
    .unwrap();
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
    let mut reader = ntuple.prepare(&field).unwrap().reader(3..5, 1, 32).unwrap();
    let previous = reader.try_next_batch().unwrap().unwrap();
    let budget = file.memory_budget();
    budget.set_limit(file.accounting().retained_bytes).unwrap();
    cancellation.cancel();

    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Cancelled);
    assert_eq!(error.read_context.unwrap().entries, Some(4..5));
    assert_eq!(reader.next_entry(), 4);
    assert!(reader.try_next_batch().unwrap().is_none());
    assert_eq!(previous.entry_range(), 3..4);
}

#[test]
fn cancellation_discards_the_projection_cache_but_keeps_retained_batches() {
    let cancellation = CancellationToken::new();
    let file = RootFile::from_source(
        MemorySource::new(include_bytes!("fixtures/ttree_projection/events.root").as_slice()),
        ReadOptions::with_budget(1_000_000)
            .unwrap()
            .with_cancellation(cancellation.clone()),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let x = tree.schema().field_named(b"x").unwrap().unwrap();
    let y = tree.schema().field_named(b"y").unwrap().unwrap();
    let plan = tree.prepare_projection(&[x, y]).unwrap();
    let mut reader = plan.reader_with_cache(0..3, 1, 100, 100_000).unwrap();
    let previous = reader.try_next_batch().unwrap().unwrap();
    let cached = reader.cached_bytes();
    assert!(cached > 0);
    let retained = file.accounting().retained_bytes;
    cancellation.cancel();

    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Cancelled);
    assert_eq!(error.read_context.unwrap().entries, Some(1..2));
    assert_eq!(reader.next_entry(), 1);
    assert_eq!(reader.cached_bytes(), 0);
    assert_eq!(file.accounting().retained_bytes + cached as u64, retained);
    assert_eq!(
        previous.column(previous.field()).unwrap().as_i32().unwrap(),
        [-10]
    );
    assert!(reader.try_next_batch().unwrap().is_none());
}

struct CancelOnWrite {
    sink: Cursor<Vec<u8>>,
    cancellation: CancellationToken,
    arm: Rc<Cell<bool>>,
    calls: Rc<Cell<usize>>,
}

impl Write for CancelOnWrite {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.calls.set(self.calls.get() + 1);
        if !bytes.is_empty() && self.arm.replace(false) {
            let written = self.sink.write(&bytes[..1])?;
            self.cancellation.cancel();
            Ok(written)
        } else {
            self.sink.write(bytes)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.sink.flush()
    }
}

impl Seek for CancelOnWrite {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.sink.seek(position)
    }
}

#[test]
fn cancellation_between_short_writes_releases_pending_storage_and_preserves_partial_output() {
    let cancellation = CancellationToken::new();
    let arm = Rc::new(Cell::new(false));
    let calls = Rc::new(Cell::new(0));
    let mut writer = FileWriter::new(
        CancelOnWrite {
            sink: Cursor::new(Vec::new()),
            cancellation: cancellation.clone(),
            arm: arm.clone(),
            calls: calls.clone(),
        },
        b"events",
        b"value.I",
        WriteOptions::new(1_000_000, 2)
            .unwrap()
            .with_cancellation(cancellation),
    )
    .unwrap();
    writer.append(&[10]).unwrap();
    let retained = writer.accounting().retained_bytes;
    let before = calls.get();
    arm.set(true);

    let error = writer.append(&[20, 30]).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Cancelled);
    assert_eq!(writer.state(), WriterState::Failed);
    assert_eq!(calls.get(), before + 1);
    assert!(writer.accounting().retained_bytes < retained);
    assert_eq!(writer.flush().unwrap_err().kind, ErrorKind::Cancelled);
    let failure = writer.abort().err().unwrap();
    assert_eq!(failure.error.kind, ErrorKind::Cancelled);
    assert_eq!(failure.progress.stage, WriteStage::Incomplete);
    assert_eq!(failure.progress.accepted_entries, 2);
    assert_eq!(failure.progress.extent, None);
    assert!(failure.destination.sink.get_ref().starts_with(b"root"));
    assert_eq!(calls.get(), before + 1);
}

#[test]
fn cancellation_before_writer_creation_leaves_the_destination_untouched() {
    let cancellation = CancellationToken::new();
    cancellation.cancel();
    let cursor = Cursor::new(vec![11, 12, 13]);
    let failure = FileWriter::new(
        cursor,
        b"events",
        b"value.I",
        WriteOptions::new(1_000_000, 2)
            .unwrap()
            .with_cancellation(cancellation),
    )
    .err()
    .unwrap();
    assert_eq!(failure.error.kind, ErrorKind::Cancelled);
    assert_eq!(failure.progress.stage, WriteStage::Untouched);
    assert_eq!(failure.destination.position(), 0);
    assert_eq!(failure.destination.into_inner(), [11, 12, 13]);
}

#[test]
fn cancelled_counted_writer_returns_the_supplied_output_without_finalizing() {
    let cancellation = CancellationToken::new();
    let branch = CountedBranch {
        name: b"value",
        primitive: PrimitiveType::I32,
        inner_dimensions: &[],
        basket_entries: 2,
    };
    let mut writer = CountedTreeWriter::new(
        Cursor::new(Vec::new()),
        b"events",
        b"size",
        &[branch],
        WriteOptions::new(1_000_000, 2)
            .unwrap()
            .with_cancellation(cancellation.clone()),
    )
    .unwrap();
    writer
        .append(
            &[1],
            &[CountedValues {
                offsets: &[0, 1],
                inner_dimensions: &[],
                values: PrimitiveSlice::I32(&[42]),
            }],
        )
        .unwrap();
    cancellation.cancel();

    let failure = writer.finish().err().unwrap();
    assert_eq!(failure.error.kind, ErrorKind::Cancelled);
    assert_eq!(failure.progress.stage, WriteStage::Incomplete);
    assert_eq!(failure.progress.accepted_entries, 1);
    let bytes = failure.destination.into_inner();
    assert!(bytes.starts_with(b"root"));
    assert!(
        RootFile::from_source(
            MemorySource::new(bytes),
            ReadOptions::with_budget(1_000_000).unwrap(),
        )
        .is_err()
    );
}
