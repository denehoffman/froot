use froot::{
    CancellationToken, Durability, ErrorKind, RNTupleWriteOptions, RNTupleWriter, ReadOptions,
    RootFile, WriteCompression, WriteStage, WriterState, io::MemorySource,
};
use std::{
    cell::{Cell, RefCell},
    io::{self, Cursor, Seek, SeekFrom, Write},
    rc::Rc,
};

#[cfg(feature = "zlib")]
#[test]
fn writes_checksummed_zlib_pages_with_raw_fallback() {
    let budget = 2 * 1024 * 1024;
    let options = RNTupleWriteOptions::new(budget, 256, 300)
        .unwrap()
        .with_compression(WriteCompression::Zlib { level: 4 });
    let mut writer =
        RNTupleWriter::new(Cursor::new(Vec::new()), b"events", b"value", options).unwrap();
    let mut values = vec![17; 256];
    values.extend_from_slice(&[i32::MIN, -33, 99, i32::MAX]);
    writer.append(&values).unwrap();
    let account = writer.memory_budget();
    account
        .set_limit(account.snapshot().retained_bytes)
        .unwrap();
    let bytes = writer.finish().unwrap().destination.into_inner();
    if let Some(directory) = std::env::var_os("FROOT_RNTUPLE_WRITE_OUTPUT") {
        std::fs::write(std::path::Path::new(&directory).join("zlib.root"), &bytes).unwrap();
    }
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(budget).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let ntuple = file.open_rntuple(&key).unwrap();
    let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
    let prepared = ntuple.prepare(&field).unwrap();
    let mut reader = prepared.reader(0..260, 129, 516).unwrap();
    for batch in reader.batches() {
        let batch = batch.unwrap();
        let range = batch.entry_range();
        assert_eq!(
            batch.column(&field).unwrap().as_i32().unwrap(),
            &values[range.start as usize..range.end as usize]
        );
    }
    assert_eq!(reader.next_entry(), 260);
}

#[cfg(feature = "zlib")]
#[test]
fn writes_zlib_pages_with_multiple_shrinking_blocks() {
    let values = vec![17; 32_767 + 16_384];
    let write = |parallel, budget| {
        let options = RNTupleWriteOptions::new(budget, 32_767, 65_535)
            .unwrap()
            .with_compression(WriteCompression::Zlib { level: 4 });
        let options = if parallel {
            options.with_parallel_compression(froot::ParallelOptions::new(2, 3_000_000).unwrap())
        } else {
            options
        };
        let sink = Sink::default();
        let mut writer = RNTupleWriter::new(sink.clone(), b"events", b"value", options).unwrap();
        writer.append(&values).unwrap();
        let accounting = writer.memory_budget();
        writer.finish().unwrap();
        let bytes = sink.0.bytes.borrow().get_ref().clone();
        (bytes, accounting.snapshot().peak_bytes)
    };
    let budget = 8 * 1024 * 1024;
    let (serial, serial_peak) = write(false, budget);
    let (bytes, parallel_peak) = write(true, budget);
    let (tight, tight_peak) = write(true, 2 * 1024 * 1024);
    assert!(parallel_peak > serial_peak);
    assert!(parallel_peak <= budget);
    assert_eq!(tight_peak, serial_peak);
    // Both the multiblock page and the final 64 KiB page should shrink.
    assert!(serial.len() < 64 * 1024);
    assert_eq!(serial, bytes);
    assert_eq!(serial, tight);
    for output in [&serial, &bytes, &tight] {
        let file = RootFile::from_source(
            MemorySource::new(output),
            ReadOptions::with_budget(2 * 1024 * 1024).unwrap(),
        )
        .unwrap();
        let keys = file.key_catalog();
        let ntuple = file
            .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
        let entries = 0..values.len() as u64;
        let batch = ntuple
            .prepare(&field)
            .unwrap()
            .reader(entries.clone(), values.len(), values.len() * 4)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap();
        assert_eq!(batch.entry_range(), entries);
        assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), values);
    }
    if let Some(directory) = std::env::var_os("FROOT_RNTUPLE_WRITE_OUTPUT") {
        std::fs::write(
            std::path::Path::new(&directory).join("zlib-multiblock.root"),
            &bytes,
        )
        .unwrap();
    }
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(2 * 1024 * 1024).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
    let prepared = ntuple.prepare(&field).unwrap();
    let batch = prepared
        .reader(32_766..32_770, 4, 16)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), &[17; 4]);

    // The serial peak includes workspace for the first compressed page. An
    // optional fetch of the next page must yield before reducing the batch.
    let account = file.memory_budget();
    let serial_read_peak = account.snapshot().peak_bytes;
    drop(batch);
    account.set_limit(serial_read_peak).unwrap();
    let mut reader = prepared
        .parallel_reader(
            32_766..32_770,
            4,
            16,
            froot::ParallelOptions::new(2, 2 * 1024 * 1024).unwrap(),
        )
        .unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 32_766..32_770);
    assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), &[17; 4]);
    assert_eq!(account.snapshot().peak_bytes, serial_read_peak);
}

#[test]
fn finalizes_incremental_and_empty_native_i32_output() {
    let values = [i32::MIN, -33, -1, 0, 99, i32::MAX, 18, -9, 42];
    for (profile, values) in [("incremental", values.as_slice()), ("empty", &[])] {
        let options = RNTupleWriteOptions::new(64_000, 3, 5).unwrap();
        let mut writer =
            RNTupleWriter::new(Cursor::new(Vec::new()), b"events", b"value", options).unwrap();
        let split = values.len().min(4);
        writer.append(&values[..split]).unwrap();
        writer.flush().unwrap();
        for chunk in values[split..].chunks(2) {
            writer.append(chunk).unwrap();
        }
        let finished = writer.finish().unwrap();
        assert_eq!(finished.entries, values.len() as u64);
        assert_eq!(finished.progress.stage, WriteStage::Flushed);
        assert_eq!(finished.extent, finished.destination.get_ref().len() as u64);
        let bytes = finished.destination.into_inner();
        if let Some(output) = std::env::var_os("FROOT_RNTUPLE_WRITE_OUTPUT") {
            std::fs::write(
                std::path::Path::new(&output).join(format!("{profile}.root")),
                &bytes,
            )
            .unwrap();
        }
        let file = RootFile::from_source(
            MemorySource::new(bytes),
            ReadOptions::with_budget(64_000).unwrap(),
        )
        .unwrap();
        let keys = file.key_catalog();
        let ntuple = file
            .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
        let mut reader = ntuple
            .prepare(&field)
            .unwrap()
            .reader(0..ntuple.entries(), 4, 16)
            .unwrap();
        let mut output = Vec::new();
        for batch in reader.batches() {
            output.extend_from_slice(batch.unwrap().column(&field).unwrap().as_i32().unwrap());
        }
        assert_eq!(output, values);
    }
}

#[derive(Default)]
struct SinkState {
    bytes: RefCell<Cursor<Vec<u8>>>,
    write_calls: Cell<usize>,
    fail_writes: Cell<bool>,
    fail_flush: Cell<bool>,
}

#[derive(Clone, Default)]
struct Sink(Rc<SinkState>);

#[test]
fn rejects_unavailable_or_unaffordable_zlib_before_writing() {
    let parallel = froot::ParallelOptions::new(2, 3_000_000).unwrap();
    let sink = Sink::default();
    let options = RNTupleWriteOptions::new(64_000, 256, 300)
        .unwrap()
        .with_parallel_compression(parallel);
    let error = RNTupleWriter::new(sink.clone(), b"events", b"value", options)
        .err()
        .unwrap();
    assert_eq!(error.error.kind, ErrorKind::Unsupported);
    assert_eq!(error.progress.stage, WriteStage::Untouched);
    assert_eq!(sink.0.write_calls.get(), 0);
    for (level, expected) in [
        (0, ErrorKind::InvalidRequest),
        (10, ErrorKind::InvalidRequest),
        (
            4,
            if cfg!(feature = "zlib") {
                ErrorKind::ResourceLimit
            } else {
                ErrorKind::Unsupported
            },
        ),
    ] {
        let options = RNTupleWriteOptions::new(64_000, 256, 300)
            .unwrap()
            .with_compression(WriteCompression::Zlib { level });
        let sink = Sink::default();
        let failed = RNTupleWriter::new(sink.clone(), b"events", b"value", options)
            .err()
            .unwrap();
        assert_eq!(failed.error.kind, expected);
        assert_eq!(failed.progress.stage, WriteStage::Untouched);
        assert_eq!(sink.0.write_calls.get(), 0);
    }
}

impl Seek for Sink {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.0.bytes.borrow_mut().seek(from)
    }
}

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write_calls.set(self.0.write_calls.get() + 1);
        if self.0.fail_writes.get() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.0.bytes.borrow_mut().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.0.fail_flush.get() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

fn inspect_entries(bytes: Vec<u8>) -> u64 {
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(64_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    file.open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap()
        .entries()
}

#[test]
fn flush_seals_a_cluster_without_publishing_a_finalized_file() {
    let sink = Sink::default();
    let mut writer = RNTupleWriter::new(
        sink.clone(),
        b"events",
        b"value",
        RNTupleWriteOptions::new(64_000, 3, 5).unwrap(),
    )
    .unwrap();
    writer.append(&[20, 21]).unwrap();
    let before = sink.0.bytes.borrow().get_ref().len();
    writer.flush().unwrap();
    assert!(sink.0.bytes.borrow().get_ref().len() > before);
    assert_eq!(writer.state(), WriterState::Open);
    assert_eq!(writer.entries(), 2);
    let incomplete = sink.0.bytes.borrow().get_ref().clone();
    assert!(
        RootFile::from_source(
            MemorySource::new(incomplete),
            ReadOptions::with_budget(64_000).unwrap()
        )
        .is_err()
    );
    let writes = sink.0.write_calls.get();
    let aborted = writer.abort().unwrap();
    assert_eq!(aborted.progress.stage, WriteStage::Incomplete);
    assert_eq!(aborted.progress.accepted_entries, 2);
    assert_eq!(aborted.destination.0.write_calls.get(), writes);
}

#[test]
fn group_index_pressure_is_recoverable_and_finish_uses_preallocated_storage() {
    let sink = Sink::default();
    let mut writer = RNTupleWriter::new(
        sink.clone(),
        b"events",
        b"value",
        RNTupleWriteOptions::new(64_000, 2, 2).unwrap(),
    )
    .unwrap();
    let budget = writer.memory_budget();
    writer.append(&[1, 2]).unwrap();
    let first_group = writer.accounting().retained_bytes;
    writer.append(&[3, 4]).unwrap();
    let before = writer.accounting();
    let group_bytes = before.retained_bytes - first_group;
    assert!(group_bytes > 0);

    // Even with enough room for the net growth, the existing index and its
    // replacement must both fit until the old groups have been copied.
    budget
        .set_limit(before.retained_bytes + 2 * group_bytes)
        .unwrap();
    let writes = sink.0.write_calls.get();
    let error = writer.append(&[5]).unwrap_err();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(writer.state(), WriterState::Open);
    assert_eq!(writer.entries(), 4);
    assert_eq!(sink.0.write_calls.get(), writes);
    assert_eq!(writer.accounting().retained_bytes, before.retained_bytes);

    budget.set_limit(before.limit_bytes).unwrap();
    writer.append(&[5]).unwrap();
    let after = writer.accounting();
    assert!(after.peak_bytes > before.peak_bytes);
    assert!(after.peak_bytes > after.retained_bytes);
    assert!(after.peak_bytes <= after.limit_bytes);
    budget.set_limit(after.retained_bytes).unwrap();
    let finished = writer.finish().unwrap();
    assert_eq!(finished.entries, 5);
    assert_eq!(inspect_entries(sink.0.bytes.borrow().get_ref().clone()), 5);
}

#[test]
fn failed_write_is_terminal_and_retains_the_original_cause_and_destination() {
    let sink = Sink::default();
    let mut writer = RNTupleWriter::new(
        sink.clone(),
        b"events",
        b"value",
        RNTupleWriteOptions::new(64_000, 2, 4).unwrap(),
    )
    .unwrap();
    sink.0.fail_writes.set(true);
    let first = writer.append(&[1, 2, 3]).unwrap_err();
    let original = std::error::Error::source(&*first)
        .unwrap()
        .downcast_ref::<io::Error>()
        .unwrap();
    assert_eq!(original.kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(writer.state(), WriterState::Failed);
    assert_eq!(writer.entries(), 2);
    let writes = sink.0.write_calls.get();
    sink.0.fail_writes.set(false);
    let error = writer.flush().unwrap_err();
    assert!(std::ptr::eq(&*error, &*first));
    let failure = writer.finish().err().unwrap();
    assert!(std::ptr::eq(&*failure.error, &*first));
    assert!(Rc::ptr_eq(&failure.destination.0, &sink.0));
    assert_eq!(failure.progress.stage, WriteStage::Incomplete);
    assert_eq!(failure.progress.accepted_entries, 2);
    assert_eq!(failure.progress.extent, None);
    assert_eq!(sink.0.write_calls.get(), writes);
}

#[test]
fn failed_flush_after_finalization_returns_valid_output_and_achieved_progress() {
    let sink = Sink::default();
    let mut writer = RNTupleWriter::new(
        sink.clone(),
        b"events",
        b"value",
        RNTupleWriteOptions::new(64_000, 2, 4).unwrap(),
    )
    .unwrap();
    writer.append(&[1, 2, 3]).unwrap();
    sink.0.fail_flush.set(true);
    let failure = writer.finish().err().unwrap();
    let bytes = failure.destination.0.bytes.borrow().get_ref().clone();
    assert_eq!(failure.progress.stage, WriteStage::Finalized);
    assert_eq!(failure.progress.extent, Some(bytes.len() as u64));
    assert_eq!(failure.error.kind, ErrorKind::Io);
    assert_eq!(inspect_entries(bytes), 3);
}

#[test]
fn a_supplied_sync_callback_observes_finalized_output() {
    let sink = Sink::default();
    let options = RNTupleWriteOptions::new(64_000, 2, 4)
        .unwrap()
        .with_durability(Durability::FileSync);
    let mut writer = RNTupleWriter::new_with_sync(sink, b"events", b"value", options, |sink| {
        let bytes = sink.0.bytes.borrow();
        if bytes.get_ref().is_empty() {
            return Ok(());
        }
        assert_eq!(inspect_entries(bytes.get_ref().clone()), 1);
        Err(io::ErrorKind::PermissionDenied.into())
    })
    .unwrap();
    writer.append(&[1]).unwrap();
    let failure = writer.finish().err().unwrap();
    assert_eq!(failure.progress.stage, WriteStage::Flushed);
    assert_eq!(failure.error.kind, ErrorKind::Io);
    assert_eq!(
        inspect_entries(failure.destination.0.bytes.borrow().get_ref().clone()),
        1
    );
}

#[test]
fn unsupported_sync_is_rejected_before_writing() {
    let options = RNTupleWriteOptions::new(64_000, 2, 4)
        .unwrap()
        .with_durability(Durability::FileSync);
    let failure = RNTupleWriter::new_with_sync(
        Cursor::new(Vec::new()),
        b"events",
        b"value",
        options,
        |sink| {
            assert!(sink.get_ref().is_empty());
            Err(io::ErrorKind::Unsupported.into())
        },
    )
    .err()
    .expect("sync capability must be checked when opening");
    assert!(failure.destination.into_inner().is_empty());
    assert_eq!(
        (failure.error.kind, failure.progress.stage),
        (ErrorKind::Unsupported, WriteStage::Untouched)
    );
    let original = std::error::Error::source(&*failure.error)
        .unwrap()
        .downcast_ref::<io::Error>()
        .unwrap();
    assert_eq!(original.kind(), io::ErrorKind::Unsupported);
}

#[test]
fn rejected_open_preserves_the_supplied_destination() {
    let options = || RNTupleWriteOptions::new(64_000, 3, 5).unwrap();
    let mut occupied = Cursor::new(vec![17u8, 19]);
    occupied.set_position(1);
    let failure = RNTupleWriter::new(&mut occupied, b"events", b"value", options())
        .err()
        .unwrap();
    assert_eq!(failure.progress.stage, WriteStage::Untouched);
    assert_eq!(failure.destination.position(), 1);
    assert_eq!(failure.destination.get_ref(), &[17, 19]);

    for (field, options, kind) in [
        (b"x.y".as_slice(), options(), ErrorKind::InvalidRequest),
        (
            b"value".as_slice(),
            options().with_durability(Durability::FileSync),
            ErrorKind::Unsupported,
        ),
    ] {
        let failure = RNTupleWriter::new(Cursor::new(Vec::new()), b"events", field, options)
            .err()
            .unwrap();
        assert_eq!(
            (failure.progress.stage, failure.error.kind),
            (WriteStage::Untouched, kind)
        );
        assert!(failure.destination.into_inner().is_empty());
    }
    let token = CancellationToken::new();
    token.cancel();
    let failure = RNTupleWriter::new(
        Cursor::new(Vec::new()),
        b"events",
        b"value",
        options().with_cancellation(token),
    )
    .err()
    .unwrap();
    assert_eq!(
        (failure.progress.stage, failure.error.kind),
        (WriteStage::Untouched, ErrorKind::Cancelled)
    );
    assert!(failure.destination.into_inner().is_empty());
}
