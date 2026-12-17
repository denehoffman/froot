use froot::{
    EncodeTarget, EncoderRegistry, ErrorKind, FieldValues, KeyCycle, MultiFileWriter,
    PrimitiveSlice, PrimitiveType, RNTupleFieldTarget, RNTupleInput, RNTupleStreamedClass,
    RNTupleWriteField, RNTupleWriteTarget, ReadOptions, RootFile, ScalarValue, StringEncoding,
    UserInfoBuilder, WriteCompression, WriteOptions, WriteStage, WriterState, io::MemorySource,
};
use std::{
    cell::Cell,
    io::{self, Cursor, Seek, SeekFrom, Write},
    rc::Rc,
};

fn field(name: &[u8], primitive: PrimitiveType) -> RNTupleWriteField<'_> {
    RNTupleWriteField::Native(RNTupleFieldTarget {
        name,
        primitive,
        dimensions: &[],
    })
}

fn metadata_and_streamed_output(compression: WriteCompression, profile: &str) {
    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(3_000_000, 2)
            .unwrap()
            .with_compression(compression),
    )
    .unwrap();
    let root = writer.root();
    let directory = writer.add_directory(&root, b"runs").unwrap();
    let tree = writer
        .add_scalar_tree(&directory, b"legacy", b"value", PrimitiveType::I32)
        .unwrap();
    let mut registry = EncoderRegistry::standard();
    registry
        .register_string(StringEncoding::TString, 128)
        .unwrap();
    let label = writer
        .add_object(
            &root,
            b"label",
            EncodeTarget::string(StringEncoding::TString),
            &registry,
        )
        .unwrap();
    writer.write_string(&label, b"mixed container").unwrap();
    let mut info = UserInfoBuilder::new(b"run notes");
    let tag = info.add_named(b"run", b"beam data").unwrap();
    info.push(&tag, b"").unwrap();
    writer.set_user_info(&tree, Some(&info)).unwrap();
    writer
        .append_scalars(&tree, PrimitiveSlice::I32(&[5]))
        .unwrap();

    let fields = [
        field(b"id", PrimitiveType::I32),
        RNTupleWriteField::Streamed {
            name: b"position",
            class: RNTupleStreamedClass::TVector3,
        },
    ];
    let budget = writer.memory_budget();
    let before = budget.snapshot();
    budget.set_limit(before.retained_bytes).unwrap();
    let target = RNTupleWriteTarget {
        fields: &fields,
        page_entries: 2,
        cluster_entries: 3,
        registry: None,
    };
    assert_eq!(
        writer
            .add_rntuple(&directory, b"modern", target)
            .err()
            .unwrap()
            .kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(budget.snapshot().retained_bytes, before.retained_bytes);
    budget.set_limit(before.limit_bytes).unwrap();
    let dataset = writer.add_rntuple(&directory, b"modern", target).unwrap();
    assert_eq!(writer.rntuple_entries(&dataset).unwrap(), 0);
    assert_eq!(
        writer
            .add_scalar_tree(&directory, b"modern", b"value", PrimitiveType::I32)
            .err()
            .unwrap()
            .kind,
        ErrorKind::InvalidRequest
    );
    writer
        .create_rntuple_attribute_set(&dataset, b"quality", &[field(b"code", PrimitiveType::I32)])
        .unwrap();

    const ROOT_PRODUCER: &[u8] = include_bytes!("fixtures/rntuple_streamed/producer.root");
    let source = RootFile::from_source(
        MemorySource::new(ROOT_PRODUCER),
        ReadOptions::with_budget(300_000).unwrap(),
    )
    .unwrap();
    let keys = source.key_catalog();
    let ntuple = source
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let position = ntuple.schema().field_named(b"v3").unwrap().unwrap();
    let plan = ntuple.prepare(&position).unwrap();
    let mut reader = plan.reader(0..4, 2, 8192).unwrap();
    for (index, input) in reader.batches().enumerate() {
        let input = input.unwrap();
        let record = input.column(&position).unwrap().as_record().unwrap();
        let start = 2 * index as i32;
        let values = [10 + start, 11 + start];
        let columns = [i32_input(&values), RNTupleInput::Streamed(record)];
        if index == 1 {
            let before = budget.snapshot();
            budget.set_limit(before.retained_bytes).unwrap();
            let error = writer.append_rntuple(&dataset, &columns).unwrap_err();
            assert_eq!(error.kind, ErrorKind::ResourceLimit);
            assert_eq!(error.progress().unwrap().accepted_entries, 4);
            assert_eq!(writer.rntuple_entries(&dataset).unwrap(), 2);
            assert_eq!(writer.state(), WriterState::Open);
            assert_eq!(budget.snapshot().retained_bytes, before.retained_bytes);
            budget.set_limit(before.limit_bytes).unwrap();
        }
        writer.append_rntuple(&dataset, &columns).unwrap();
        writer
            .append_scalars(&tree, PrimitiveSlice::I32(&[6 + index as i32]))
            .unwrap();
    }
    let before = budget.snapshot();
    budget.set_limit(before.retained_bytes).unwrap();
    let error = writer
        .append_rntuple_attribute(&dataset, b"quality", 1, 2, &[i32_input(&[42])])
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(error.progress().unwrap().accepted_entries, 7);
    assert_eq!(writer.state(), WriterState::Open);
    assert_eq!(budget.snapshot().retained_bytes, before.retained_bytes);
    budget.set_limit(before.limit_bytes).unwrap();
    writer
        .append_rntuple_attribute(&dataset, b"quality", 1, 2, &[i32_input(&[42])])
        .unwrap();
    assert_eq!(writer.rntuple_entries(&dataset).unwrap(), 4);
    budget.set_limit(budget.snapshot().retained_bytes).unwrap();
    let completed = writer.finish().unwrap();
    assert_eq!(completed.progress.accepted_entries, 7);
    let bytes = completed.destination.into_inner();
    if let Some(directory) = std::env::var_os("FROOT_MIXED_OUTPUT_DIR") {
        std::fs::write(
            std::path::Path::new(&directory).join(format!("{profile}.root")),
            &bytes,
        )
        .unwrap();
    }

    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let root = file.root_directory();
    assert_eq!(root.key_catalog().keys().count(), 2);
    assert!(root.key_latest(b"label").unwrap().is_some());
    let directory = root
        .open_directory(&root.key_latest(b"runs").unwrap().unwrap())
        .unwrap();
    assert_eq!(directory.key_catalog().keys().count(), 2);
    assert!(directory.key_latest(b"quality").unwrap().is_none());
    let tree = directory
        .open_tree(&directory.key_latest(b"legacy").unwrap().unwrap())
        .unwrap();
    assert_eq!(
        tree.load_user_info().unwrap().unwrap().name_bytes(),
        b"run notes"
    );
    let dataset = directory
        .open_rntuple(&directory.key_latest(b"modern").unwrap().unwrap())
        .unwrap();
    let value = tree.schema().field_named(b"value").unwrap().unwrap();
    let legacy = tree.prepare(&value).unwrap();
    let tree_batch = legacy
        .reader(0..3, 3, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let id = dataset.schema().field_named(b"id").unwrap().unwrap();
    let native = dataset.prepare(&id).unwrap();
    let mut ids = native.reader(2..3, 1, 4096).unwrap();
    let position = dataset.schema().field_named(b"position").unwrap().unwrap();
    let plan = dataset.prepare(&position).unwrap();
    let mut positions = plan.reader(2..3, 1, 4096).unwrap();
    let set = dataset.open_attribute_set("quality").unwrap().unwrap();
    let mut attributes = set.reader(0..1, 1, 4096).unwrap();
    let budget = file.memory_budget();
    let before = budget.snapshot();
    budget.set_limit(before.retained_bytes).unwrap();
    for error in [
        ids.try_next_batch().err().unwrap(),
        positions.try_next_batch().err().unwrap(),
        attributes.try_next_batch().err().unwrap(),
    ] {
        assert_eq!(error.kind, ErrorKind::ResourceLimit);
        assert_eq!(
            error.read_context.unwrap().accounting.retained_bytes,
            before.retained_bytes
        );
    }
    assert_eq!(
        (
            ids.next_entry(),
            positions.next_entry(),
            attributes.next_entry()
        ),
        (2, 2, 0)
    );
    assert_eq!(file.accounting().retained_bytes, before.retained_bytes);
    budget.set_limit(before.limit_bytes).unwrap();

    assert_eq!(
        tree_batch.column(&value).unwrap().as_i32().unwrap(),
        [5, 6, 7]
    );
    let native_batch = ids.try_next_batch().unwrap().unwrap();
    assert_eq!(native_batch.entry_range(), 2..3);
    assert_eq!(native_batch.column(&id).unwrap().as_i32().unwrap(), [12]);
    let batch = attributes.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.range(0).unwrap(), 1..3);
    let records = batch.records();
    let code = records.field_named(b"code").unwrap().unwrap();
    assert_eq!(records.row(0).unwrap().i32(&code).unwrap(), 42);
    let batch = positions.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 2..3);
    let position = batch.row(0).unwrap().record(&position).unwrap();
    let x = position.field_named(b"fX").unwrap().unwrap();
    assert_eq!(position.scalar(&x).unwrap(), ScalarValue::F64(-2.5));
}

#[test]
fn writes_raw_mixed_metadata_and_streamed_columns() {
    metadata_and_streamed_output(WriteCompression::Raw, "raw");
}

#[cfg(feature = "zlib")]
#[test]
fn writes_zlib_mixed_metadata_and_streamed_columns() {
    metadata_and_streamed_output(WriteCompression::Zlib { level: 4 }, "zlib");
}

#[test]
fn dropping_a_tree_batch_allows_an_oversized_rntuple_value_under_the_same_limit() {
    let options = WriteOptions::new(1_000_000, 2048).unwrap();
    let mut writer = MultiFileWriter::new(Cursor::new(Vec::new()), options).unwrap();
    let root = writer.root();
    let tree = writer
        .add_scalar_tree(&root, b"legacy", b"value", PrimitiveType::I32)
        .unwrap();
    let ntuple = writer
        .add_rntuple(
            &root,
            b"modern",
            RNTupleWriteTarget {
                fields: &[RNTupleWriteField::Bytes(b"value")],
                page_entries: 16,
                cluster_entries: 32,
                registry: None,
            },
        )
        .unwrap();
    let tree_entries = 12_288;
    writer
        .append_scalars(&tree, PrimitiveSlice::I32(&vec![37; tree_entries]))
        .unwrap();
    let value = vec![b'x'; 1536];
    writer
        .append_rntuple(&ntuple, &[RNTupleInput::Bytes(&[&value])])
        .unwrap();
    let output = writer.finish().unwrap().destination.into_inner();

    let options = ReadOptions::with_budget(1_000_000).unwrap();
    let file = RootFile::from_source(MemorySource::new(output), options).unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"legacy").unwrap().unwrap())
        .unwrap();
    let tree_field = tree.schema().field_named(b"value").unwrap().unwrap();
    let tree_plan = tree.prepare(&tree_field).unwrap();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"modern").unwrap().unwrap())
        .unwrap();
    let ntuple_field = ntuple.schema().field_named(b"value").unwrap().unwrap();
    let ntuple_plan = ntuple.prepare(&ntuple_field).unwrap();
    let mut reader = ntuple_plan.reader(0..1, 1, 32).unwrap();
    let legacy = tree_plan
        .reader(0..tree_entries as u64, tree_entries, tree_entries * 4)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(legacy.entry_range(), 0..tree_entries as u64);
    let budget = file.memory_budget();
    let limit = budget.snapshot().retained_bytes;
    budget.set_limit(limit).unwrap();
    assert_eq!(
        reader.try_next_batch().err().unwrap().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(reader.next_entry(), 0);
    assert_eq!(budget.snapshot().retained_bytes, limit);
    assert_eq!(legacy.column(&tree_field).unwrap().as_i32().unwrap()[0], 37);
    drop(legacy);

    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 0..1);
    assert_eq!(
        batch
            .column(&ntuple_field)
            .unwrap()
            .as_bytes()
            .unwrap()
            .row(0)
            .unwrap(),
        value
    );
    assert_eq!(budget.snapshot().limit_bytes, limit);
}

#[test]
fn rntuple_io_failure_is_terminal_for_the_mixed_owner() {
    struct Sink {
        bytes: Cursor<Vec<u8>>,
        fail: Rc<Cell<bool>>,
    }
    impl Seek for Sink {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.bytes.seek(position)
        }
    }
    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.fail.get() {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.bytes.write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let fail = Rc::new(Cell::new(false));
    let sink = Sink {
        bytes: Cursor::new(Vec::new()),
        fail: fail.clone(),
    };
    let mut file = MultiFileWriter::new(sink, WriteOptions::new(200_000, 2).unwrap()).unwrap();
    let root = file.root();
    let tree = file
        .add_scalar_tree(&root, b"legacy", b"value", PrimitiveType::I32)
        .unwrap();
    let fields = [field(b"value", PrimitiveType::I32)];
    let ntuple = file
        .add_rntuple(
            &root,
            b"modern",
            RNTupleWriteTarget {
                fields: &fields,
                page_entries: 1,
                cluster_entries: 1,
                registry: None,
            },
        )
        .unwrap();
    file.append_scalars(&tree, PrimitiveSlice::I32(&[7]))
        .unwrap();
    fail.set(true);
    let first = file
        .append_rntuple(&ntuple, &[i32_input(&[22])])
        .unwrap_err();
    assert_eq!(first.kind, ErrorKind::Io);
    assert_eq!(file.state(), WriterState::Failed);
    fail.set(false);
    let error = file
        .append_scalars(&tree, PrimitiveSlice::I32(&[9]))
        .unwrap_err();
    assert_eq!(error.context, first.context);
    let failure = file.finish().err().unwrap();
    assert_eq!(failure.error.context, first.context);
    assert_eq!(failure.progress.stage, WriteStage::Incomplete);
    assert!(
        RootFile::from_source(
            MemorySource::new(failure.destination.bytes.into_inner()),
            ReadOptions::with_budget(200_000).unwrap()
        )
        .is_err()
    );
}

fn i32_input(values: &[i32]) -> RNTupleInput<'_> {
    RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::I32(values)))
}

#[test]
fn interleaves_tree_and_rntuple_cycles_in_one_nested_directory() {
    let mut file = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(200_000, 2).unwrap(),
    )
    .unwrap();
    let root = file.root();
    let directory = file.add_directory(&root, b"analysis").unwrap();
    let tree = file
        .add_scalar_tree(&directory, b"events", b"value", PrimitiveType::I32)
        .unwrap();
    file.append_scalars(&tree, PrimitiveSlice::I32(&[4]))
        .unwrap();
    let fields = [field(b"value", PrimitiveType::I32)];
    let ntuple = file
        .add_rntuple_with_cycle(
            &directory,
            b"events",
            RNTupleWriteTarget {
                fields: &fields,
                page_entries: 2,
                cluster_entries: 3,
                registry: None,
            },
            KeyCycle::Next,
        )
        .unwrap();
    file.append_rntuple(&ntuple, &[i32_input(&[11, -7])])
        .unwrap();
    file.append_scalars(&tree, PrimitiveSlice::I32(&[8, 12]))
        .unwrap();
    file.append_rntuple(&ntuple, &[i32_input(&[6, 20])])
        .unwrap();
    file.flush().unwrap();
    let budget = file.memory_budget();
    budget.set_limit(budget.snapshot().retained_bytes).unwrap();
    let finished = file.finish().unwrap();
    assert_eq!(finished.entries(&tree).unwrap(), 3);
    assert_eq!(finished.rntuple_entries(&ntuple).unwrap(), 4);
    assert_eq!(finished.progress.accepted_entries, 7);
    let bytes = finished.destination.into_inner();
    if let Some(directory) = std::env::var_os("FROOT_MIXED_OUTPUT_DIR") {
        std::fs::write(std::path::Path::new(&directory).join("cycles.root"), &bytes).unwrap();
    }

    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(200_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let directory = file
        .root_directory()
        .open_directory(&keys.key_latest(b"analysis").unwrap().unwrap())
        .unwrap();
    let keys = directory.key_catalog();
    assert_eq!(keys.keys().count(), 2);
    let first = keys.key_exact(b"events", 1).unwrap().unwrap();
    let tree = directory.open_tree(&first).unwrap();
    let field = tree.schema().field_named(b"value").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let batch = plan
        .reader(0..3, 3, 12)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), [4, 8, 12]);
    let latest = keys.key_latest(b"events").unwrap().unwrap();
    assert_eq!(latest.cycle(), 2);
    let ntuple = directory.open_rntuple(&latest).unwrap();
    let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
    let plan = ntuple.prepare(&field).unwrap();
    let batch = plan
        .reader(0..4, 4, 16)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(
        batch.column(&field).unwrap().as_i32().unwrap(),
        [11, -7, 6, 20]
    );
}
