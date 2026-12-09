use froot::{
    ErrorKind, FieldValues, PrimitiveSlice, PrimitiveType, RNTupleFieldTarget, RNTupleInput,
    RNTupleStreamedClass, RNTupleWriteField, RNTupleWriteOptions, RNTupleWriter, ReadOptions,
    RootFile, WriteError, WriteStage, WriterState, io::MemorySource,
};
use std::{
    cell::Cell,
    io::{self, Cursor, Seek, SeekFrom, Write},
    rc::Rc,
};

fn i32_input(values: &[i32]) -> RNTupleInput<'_> {
    RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::I32(values)))
}

fn i32_field(name: &[u8]) -> RNTupleWriteField<'_> {
    RNTupleWriteField::Native(RNTupleFieldTarget {
        name,
        primitive: PrimitiveType::I32,
        dimensions: &[],
    })
}

fn append_calibration(
    writer: &mut RNTupleWriter<Cursor<Vec<u8>>>,
    start: u64,
    length: u64,
    code: i32,
    label: &[u8],
    hits: &[i32],
) -> Result<(), WriteError> {
    writer.append_attribute(
        b"calibration",
        start,
        length,
        &[
            i32_input(&[code]),
            RNTupleInput::Bytes(&[label]),
            RNTupleInput::Sequence {
                offsets: &[0, hits.len()],
                elements: &i32_input(hits),
            },
        ],
    )
}

#[cfg(feature = "zlib")]
#[test]
fn shares_page_compression_with_a_linked_attribute_set() {
    use froot::WriteCompression;

    let budget = 2 * 1024 * 1024;
    let options = RNTupleWriteOptions::new(budget, 64, 128)
        .unwrap()
        .with_compression(WriteCompression::Zlib { level: 4 });
    let mut writer =
        RNTupleWriter::new(Cursor::new(Vec::new()), b"events", b"event", options).unwrap();
    writer
        .create_attribute_set(b"labels", &[RNTupleWriteField::Bytes(b"label")])
        .unwrap();
    writer.append(&[7; 64]).unwrap();
    let label = [b'x'; 1137];
    writer
        .append_attribute(b"labels", 0, 64, &[RNTupleInput::Bytes(&[&label])])
        .unwrap();
    let account = writer.memory_budget();
    account
        .set_limit(account.snapshot().retained_bytes)
        .unwrap();
    let bytes = writer.finish().unwrap().destination.into_inner();

    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(budget).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let owner = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let set = owner.open_attribute_set("labels").unwrap().unwrap();
    let batch = set
        .reader(0..1, 1, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let records = batch.records();
    let field = records.field_named(b"label").unwrap().unwrap();
    assert_eq!(batch.range(0).unwrap(), 0..64);
    assert_eq!(records.row(0).unwrap().bytes(&field).unwrap(), label);
}

#[test]
fn writes_original_explicit_ranges_through_the_owner() {
    let mut writer = RNTupleWriter::new(
        Cursor::new(Vec::new()),
        b"events",
        b"event",
        RNTupleWriteOptions::new(256_000, 2, 3).unwrap(),
    )
    .unwrap();
    let hit = i32_field(b"_0");
    let schema = [
        i32_field(b"code"),
        RNTupleWriteField::Bytes(b"label"),
        RNTupleWriteField::Sequence {
            name: b"hits",
            element: &hit,
        },
    ];
    writer
        .create_attribute_set(b"calibration", &schema)
        .unwrap();
    writer.append(&[0, 1, 2]).unwrap();
    append_calibration(&mut writer, 3, 0, 10, b"old EOF", &[]).unwrap();
    writer.create_attribute_set(b"range_only", &[]).unwrap();
    writer.append_attribute(b"range_only", 0, 3, &[]).unwrap();
    writer.flush().unwrap();
    writer.append(&[3, 4, 5]).unwrap();
    append_calibration(&mut writer, 1, 4, 20, b"retrospective", &[5, -5]).unwrap();
    let error = append_calibration(&mut writer, 2, u64::MAX, 90, b"invalid", &[]).unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    append_calibration(&mut writer, 2, 2, 30, b"overlap", &[14]).unwrap();
    writer.append(&[6, 7]).unwrap();
    writer
        .create_attribute_set("café".as_bytes(), &[i32_field(b"code")])
        .unwrap();

    let finished = writer.finish().unwrap();
    let bytes = finished.destination.into_inner();
    if let Some(output) = std::env::var_os("FROOT_RNTUPLE_ATTRIBUTE_WRITE_OUTPUT") {
        std::fs::write(output, &bytes).unwrap();
    }
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(128_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    assert_eq!(keys.keys().count(), 1);
    assert!(keys.key_latest(b"calibration").unwrap().is_none());
    let owner = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(owner.entries(), 8);
    assert_eq!(
        owner
            .attribute_sets()
            .map(|set| set.name)
            .collect::<Vec<_>>(),
        ["calibration", "range_only", "café"]
    );
    assert_eq!(
        owner.open_attribute_set("café").unwrap().unwrap().entries(),
        0
    );
    let only = owner.open_attribute_set("range_only").unwrap().unwrap();
    let ranges = only
        .reader(0..1, 1, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(ranges.range(0).unwrap(), 0..3);
    assert!(ranges.records().fields().next().is_none());
    let set = owner.open_attribute_set("calibration").unwrap().unwrap();
    let mut reader = set.reader(0..set.entries(), 3, 4096).unwrap();
    let rows = reader
        .batches()
        .flat_map(|batch| {
            let batch = batch.unwrap();
            let record = batch.records();
            let code = record.field_named(b"code").unwrap().unwrap();
            let label = record.field_named(b"label").unwrap().unwrap();
            let hits = record.field_named(b"hits").unwrap().unwrap();
            let hits = record
                .column(&hits)
                .unwrap()
                .as_primitive_sequence()
                .unwrap();
            batch
                .entry_range()
                .enumerate()
                .map(|(row, id)| {
                    let values = record.row(row).unwrap();
                    let PrimitiveSlice::I32(hits) = hits.row(row).unwrap().values() else {
                        panic!("wrong hits type")
                    };
                    (
                        id,
                        batch.range(row).unwrap(),
                        values.i32(&code).unwrap(),
                        values.bytes(&label).unwrap().to_vec(),
                        hits.to_vec(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            (0, 3..3, 10, b"old EOF".to_vec(), vec![]),
            (1, 1..5, 20, b"retrospective".to_vec(), vec![5, -5]),
            (2, 2..4, 30, b"overlap".to_vec(), vec![14]),
        ]
    );
}

#[test]
fn attribute_preflight_rejects_bad_inputs_and_preserves_accepted_rows() {
    let mut writer = RNTupleWriter::new(
        Cursor::new(Vec::new()),
        b"events",
        b"event",
        RNTupleWriteOptions::new(256_000, 2, 3).unwrap(),
    )
    .unwrap();
    let schema = [i32_field(b"code")];
    for name in [b"".as_slice(), b"__reserved", b"\xff"] {
        assert_eq!(
            writer.create_attribute_set(name, &schema).unwrap_err().kind,
            ErrorKind::InvalidRequest
        );
    }
    let streamed = RNTupleWriteField::Streamed {
        name: b"point",
        class: RNTupleStreamedClass::TVector3,
    };
    assert_eq!(
        writer
            .create_attribute_set(b"points", &[streamed])
            .unwrap_err()
            .kind,
        ErrorKind::InvalidRequest
    );
    writer.append(&[7]).unwrap();
    let before = writer.accounting().retained_bytes;
    writer.create_attribute_set(b"samples", &schema).unwrap();
    assert!(writer.accounting().retained_bytes > before);
    writer
        .append_attribute(b"samples", 0, 1, &[i32_input(&[11])])
        .unwrap();
    for error in [
        writer.create_attribute_set(b"samples", &[]).unwrap_err(),
        writer
            .append_attribute(b"unknown", 0, 1, &[i32_input(&[22])])
            .unwrap_err(),
        writer
            .append_attribute(b"samples", 2, 0, &[i32_input(&[22])])
            .unwrap_err(),
        writer
            .append_attribute(b"samples", 0, 2, &[i32_input(&[22])])
            .unwrap_err(),
        writer
            .append_attribute(b"samples", 0, 1, &[i32_input(&[22, 33])])
            .unwrap_err(),
    ] {
        assert_eq!(error.kind, ErrorKind::InvalidRequest);
    }
    let budget = writer.memory_budget();
    let before = budget.snapshot();
    budget.set_limit(before.retained_bytes).unwrap();
    let error = writer
        .append_attribute(b"samples", 0, 0, &[i32_input(&[22])])
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(error.schema().unwrap().dataset_name(), b"samples");
    assert_eq!(writer.state(), WriterState::Open);
    assert_eq!(writer.accounting().retained_bytes, before.retained_bytes);
    budget.set_limit(before.limit_bytes).unwrap();
    writer
        .append_attribute(b"samples", 1, 0, &[i32_input(&[33])])
        .unwrap();
    budget
        .set_limit(writer.accounting().retained_bytes)
        .unwrap();
    let bytes = writer.finish().unwrap().destination.into_inner();
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(128_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let owner = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let set = owner.open_attribute_set("samples").unwrap().unwrap();
    let batch = set
        .reader(0..set.entries(), 2, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let records = batch.records();
    let code = records.field_named(b"code").unwrap().unwrap();
    assert_eq!(records.column(&code).unwrap().as_i32().unwrap(), [11, 33]);
}

struct FailingSink {
    data: Cursor<Vec<u8>>,
    fail_writes: Rc<Cell<bool>>,
}

impl Write for FailingSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.fail_writes.get() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.data.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for FailingSink {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.data.seek(from)
    }
}

#[test]
fn attribute_write_failures_are_terminal_for_the_owner() {
    for fail_at_finish in [false, true] {
        let fail_writes = Rc::new(Cell::new(false));
        let sink = FailingSink {
            data: Cursor::new(Vec::new()),
            fail_writes: fail_writes.clone(),
        };
        let mut writer = RNTupleWriter::new(
            sink,
            b"events",
            b"event",
            RNTupleWriteOptions::new(256_000, 2, 3).unwrap(),
        )
        .unwrap();
        writer.append(&[0, 1, 2]).unwrap();
        writer.create_attribute_set(b"samples", &[]).unwrap();
        writer.append_attribute(b"samples", 0, 2, &[]).unwrap();
        fail_writes.set(true);
        let append_error = if fail_at_finish {
            None
        } else {
            let error = writer.append_attribute(b"samples", 1, 2, &[]).unwrap_err();
            assert_eq!(writer.state(), WriterState::Failed);
            fail_writes.set(false);
            Some(error)
        };
        let failure = writer.finish().err().unwrap();
        assert_eq!(failure.error.kind, ErrorKind::Io);
        assert_eq!(failure.error.schema().unwrap().dataset_name(), b"samples");
        if let Some(error) = append_error {
            assert!(std::ptr::eq(&*failure.error, &*error));
        }
        assert_eq!(failure.progress.accepted_entries, 3);
        assert_eq!(failure.progress.stage, WriteStage::Incomplete);
        assert!(
            RootFile::from_source(
                MemorySource::new(failure.destination.data.into_inner()),
                ReadOptions::with_budget(128_000).unwrap(),
            )
            .is_err()
        );
    }
}
