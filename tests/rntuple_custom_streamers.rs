#[path = "fixtures/custom_streamers/consumer/src/lib.rs"]
mod external;

use external::{Codec, NAME, register_decoder};
use froot::{
    DecoderRegistry, ErrorKind, ParallelOptions, ReadOptions, RecordView, RegistrationPolicy,
    RootFile, Shape,
    io::{ByteSource, MemorySource},
};
use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

const PRODUCERS: [&[u8]; 2] = [
    include_bytes!("fixtures/rntuple_custom_streamers/version-1.root"),
    include_bytes!("fixtures/rntuple_custom_streamers/version-2.root"),
];
const BUDGET: u64 = 196_608;
const CHECKSUM: u32 = 564_890_707;

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(BUDGET).unwrap(),
    )
    .unwrap()
}

fn check_base(view: RecordView<'_>, id: u32, bits: u32) {
    let field = view.field_named(b"TObject").unwrap().unwrap();
    let base = view.record(&field).unwrap();
    let field = |name| base.field_named(name).unwrap().unwrap();
    assert_eq!(base.u32(&field(b"fUniqueID")).unwrap(), id);
    assert_eq!(base.u32(&field(b"fBits")).unwrap(), bits);
}

fn check_record(record: RecordView<'_>, row: u64) {
    let field = |name| record.field_named(name).unwrap().unwrap();
    assert_eq!(record.i32(&field(b"id")).unwrap(), row as i32 * 13 - 37);
    let expected = if row == 3 { -0.0 } else { row as f64 + 0.125 };
    assert_eq!(
        record.f64(&field(b"energy")).unwrap().to_bits(),
        expected.to_bits()
    );
    check_base(record, 700 + row as u32, 1 << 9);
    let momentum = record.record(&field(b"momentum")).unwrap();
    check_base(momentum, 900 + row as u32, 0);
    for (name, expected) in [
        (b"fX", row as f64 + 0.25),
        (b"fY", -(row as f64) - 0.5),
        (b"fZ", 100. + row as f64),
    ] {
        assert_eq!(
            momentum
                .f64(&momentum.field_named(name).unwrap().unwrap())
                .unwrap(),
            expected
        );
    }
}

#[test]
fn binds_only_the_registered_version_and_reads_the_producer_class_body() {
    struct WorkerTrace<'a> {
        source: MemorySource<&'a [u8]>,
        caller: thread::ThreadId,
        worker_read: AtomicBool,
    }
    impl ByteSource for WorkerTrace<'_> {
        fn len(&self) -> u64 {
            self.source.len()
        }

        fn read_exact_at(&self, offset: u64, output: &mut [u8]) -> io::Result<()> {
            if thread::current().id() != self.caller {
                self.worker_read.store(true, Ordering::Relaxed);
            }
            self.source.read_exact_at(offset, output)
        }
    }
    for (i, bytes) in PRODUCERS.into_iter().enumerate() {
        let version = i as u16 + 1;
        let file = RootFile::from_source(
            WorkerTrace {
                source: MemorySource::new(bytes),
                caller: thread::current().id(),
                worker_read: AtomicBool::default(),
            },
            ReadOptions::with_budget(BUDGET).unwrap(),
        )
        .unwrap();
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let mut registry = DecoderRegistry::standard();
        let other = Codec::default();
        register_decoder(
            &mut registry,
            3 - version,
            other.clone(),
            RegistrationPolicy::RejectConflict,
        )
        .unwrap();

        for source in [
            file.open_rntuple(&key).unwrap(),
            file.open_rntuple_with_registry(&key, &registry).unwrap(),
        ] {
            let discovered = source
                .fields()
                .find(|field| field.name == "record")
                .unwrap();
            assert_eq!(discovered.type_version, u32::from(version));
            assert_eq!(discovered.type_checksum, Some(CHECKSUM));
            let field = source.schema().field_named(b"record").unwrap().unwrap();
            assert_eq!(
                source.prepare(&field).err().unwrap().kind,
                ErrorKind::Unsupported
            );
            let native = source.schema().field_named(b"row").unwrap().unwrap();
            let plan = source.prepare(&native).unwrap();
            let mut reader = plan.reader(2..4, 2, 1024).unwrap();
            let batch = reader.try_next_batch().unwrap().unwrap();
            assert_eq!(batch.column(&native).unwrap().as_i32().unwrap(), &[2, 3]);
        }
        assert_eq!(other.calls.get(), 0);

        let selected = Codec::default();
        register_decoder(
            &mut registry,
            version,
            selected.clone(),
            RegistrationPolicy::RejectConflict,
        )
        .unwrap();
        let source = file.open_rntuple_with_registry(&key, &registry).unwrap();
        let replacement = Codec::default();
        register_decoder(
            &mut registry,
            version,
            replacement.clone(),
            RegistrationPolicy::Replace,
        )
        .unwrap();
        let field = source.schema().field_named(b"record").unwrap().unwrap();
        assert_eq!(field.shape(), Some(Shape::Record));
        let plan = source.prepare(&field).unwrap();
        let mut reader = plan
            .parallel_reader(1..7, 4, 4096, ParallelOptions::new(2, 4096).unwrap())
            .unwrap();
        let mut expected = 1..7;
        for batch in reader.batches() {
            let batch = batch.unwrap();
            let source_class = batch.source_class().unwrap();
            assert_eq!(
                (
                    source_class.name(),
                    source_class.version(),
                    source_class.checksum()
                ),
                (NAME, version, Some(CHECKSUM))
            );
            assert_eq!(
                source_class
                    .catalog()
                    .resolve(b"TVector3", Some(3))
                    .unwrap()
                    .checksum(),
                Some(0xabb6be1e)
            );
            let records = batch.column(&field).unwrap().as_record().unwrap();
            for (local, row) in batch.entry_range().enumerate() {
                assert_eq!(Some(row), expected.next());
                check_record(records.row(local).unwrap(), row);
            }
        }
        assert!(expected.is_empty());
        assert_eq!(selected.calls.get(), 6);
        assert_eq!(replacement.calls.get(), 0);
        assert!(file.source().worker_read.load(Ordering::Relaxed));
    }
}

#[test]
fn writes_and_reads_both_explicit_custom_target_versions() {
    use external::register_encoder;
    use froot::{
        EncodeTarget, EncoderRegistry, FieldValues, PrimitiveSlice, PrimitiveType,
        RNTupleFieldTarget, RNTupleInput, RNTupleWriteField, RNTupleWriteOptions, RNTupleWriter,
    };
    use std::io::Cursor;

    for (i, bytes) in PRODUCERS.into_iter().enumerate() {
        let from = i as u16 + 1;
        let target = 3 - from;
        let file = open(bytes);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let mut decoders = DecoderRegistry::standard();
        for version in [1, 2] {
            register_decoder(
                &mut decoders,
                version,
                Codec::default(),
                RegistrationPolicy::RejectConflict,
            )
            .unwrap();
        }
        let source = file.open_rntuple_with_registry(&key, &decoders).unwrap();
        let field = source.schema().field_named(b"record").unwrap().unwrap();
        let plan = source.prepare(&field).unwrap();
        let mut reader = plan.reader(0..7, 3, 4096).unwrap();
        let specification = [
            RNTupleWriteField::Native(RNTupleFieldTarget {
                name: b"row",
                primitive: PrimitiveType::I32,
                dimensions: &[],
            }),
            RNTupleWriteField::CustomStreamed {
                name: b"record",
                target: EncodeTarget::objectwise(NAME, target),
            },
        ];
        let options = || RNTupleWriteOptions::new(400_000, 2, 5).unwrap();
        let mut encoders = EncoderRegistry::standard();
        let unused = Codec::default();
        register_encoder(
            &mut encoders,
            from,
            unused.clone(),
            RegistrationPolicy::RejectConflict,
        )
        .unwrap();
        let failed = RNTupleWriter::new_fields_with_registry(
            Cursor::new(Vec::new()),
            b"events",
            &specification,
            &encoders,
            options(),
        )
        .err()
        .unwrap();
        assert_eq!(failed.error.kind, ErrorKind::Unsupported);
        assert!(failed.destination.into_inner().is_empty());
        assert_eq!(unused.calls.get(), 0);

        let codec = Codec::default();
        register_encoder(
            &mut encoders,
            target,
            codec.clone(),
            RegistrationPolicy::RejectConflict,
        )
        .unwrap();
        let mut writer = RNTupleWriter::new_fields_with_registry(
            Cursor::new(Vec::new()),
            b"events",
            &specification,
            &encoders,
            options(),
        )
        .unwrap();
        let replacement = Codec::default();
        register_encoder(
            &mut encoders,
            target,
            replacement.clone(),
            RegistrationPolicy::Replace,
        )
        .unwrap();
        for batch in reader.batches() {
            let batch = batch.unwrap();
            let rows: Vec<_> = batch.entry_range().map(|row| row as i32).collect();
            writer
                .append_columns(&[
                    RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::I32(&rows))),
                    RNTupleInput::Streamed(batch.column(&field).unwrap().as_record().unwrap()),
                ])
                .unwrap();
        }
        let output = writer.finish().unwrap().destination.into_inner();
        assert_eq!(codec.calls.get(), 7);
        assert_eq!(replacement.calls.get(), 0);
        let written = open(&output);
        let keys = written.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let readback = written.open_rntuple_with_registry(&key, &decoders).unwrap();
        let field = readback.schema().field_named(b"record").unwrap().unwrap();
        let plan = readback.prepare(&field).unwrap();
        let mut reader = plan.reader(0..7, 4, 4096).unwrap();
        let mut expected = 0..7;
        for batch in reader.batches() {
            let batch = batch.unwrap();
            assert_eq!(batch.source_class().unwrap().version(), target);
            assert_eq!(batch.source_class().unwrap().checksum(), Some(CHECKSUM));
            let records = batch.column(&field).unwrap().as_record().unwrap();
            for (local, row) in batch.entry_range().enumerate() {
                assert_eq!(Some(row), expected.next());
                check_record(records.row(local).unwrap(), row);
            }
        }
        assert!(expected.is_empty());
        if let Some(path) = std::env::var_os(format!("FROOT_RNTUPLE_CUSTOM_OUTPUT_V{target}")) {
            std::fs::write(path, output).unwrap();
        }
    }
}

#[test]
fn rejects_an_unadmitted_body_version_before_dispatch_or_publication() {
    let mut corrupted = PRODUCERS[0].to_vec();
    let size_and_offset = {
        let file = open(&corrupted);
        let keys = file.key_catalog();
        let source = file
            .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let extent = source.cluster_groups()[0].page_list;
        let start = extent.offset as usize;
        let list = &corrupted[start..start + extent.stored_bytes as usize];
        let frame_end = |at: usize| {
            at + i64::from_le_bytes(list[at..at + 8].try_into().unwrap()).unsigned_abs() as usize
        };
        let location_list = frame_end(16) + 12;
        let columns = location_list + 12;
        let record_index = frame_end(columns);
        let record_bytes = frame_end(record_index) + 12;
        let size = u32::from_le_bytes(list[record_bytes + 4..record_bytes + 8].try_into().unwrap())
            as usize;
        let offset = u64::from_le_bytes(
            list[record_bytes + 8..record_bytes + 16]
                .try_into()
                .unwrap(),
        ) as usize;
        (size, offset)
    };
    let (size, physical) = size_and_offset;
    let page = &mut corrupted[physical..physical + size + 8];
    assert_eq!(u16::from_be_bytes(page[4..6].try_into().unwrap()), 1);
    page[4..6].copy_from_slice(&3u16.to_be_bytes());
    let checksum = xxhash_rust::xxh3::xxh3_64(&page[..size]);
    page[size..].copy_from_slice(&checksum.to_le_bytes());

    let input = open(&corrupted);
    let keys = input.key_catalog();
    let mut registry = DecoderRegistry::standard();
    let first = Codec::default();
    let second = Codec::default();
    register_decoder(
        &mut registry,
        1,
        first.clone(),
        RegistrationPolicy::RejectConflict,
    )
    .unwrap();
    register_decoder(
        &mut registry,
        2,
        second.clone(),
        RegistrationPolicy::RejectConflict,
    )
    .unwrap();
    let dataset = input
        .open_rntuple_with_registry(&keys.key_latest(b"events").unwrap().unwrap(), &registry)
        .unwrap();
    let field = dataset.schema().field_named(b"record").unwrap().unwrap();
    let plan = dataset.prepare(&field).unwrap();
    let mut reader = plan.reader(0..3, 3, 4096).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.object_context().unwrap().observed_version, Some(3));
    assert_eq!(error.offset, physical as u64 + 4);
    assert_eq!(reader.next_entry(), 0);
    assert_eq!(first.calls.get(), 0);
    assert_eq!(second.calls.get(), 0);
}

#[test]
fn a_custom_decoder_workspace_refusal_can_be_retried_at_the_same_entry() {
    let input = open(PRODUCERS[0]);
    let keys = input.key_catalog();
    let codec = Codec::default().with_decode_workspace(64 * 1024);
    let mut registry = DecoderRegistry::standard();
    register_decoder(
        &mut registry,
        1,
        codec.clone(),
        RegistrationPolicy::RejectConflict,
    )
    .unwrap();
    let dataset = input
        .open_rntuple_with_registry(&keys.key_latest(b"events").unwrap().unwrap(), &registry)
        .unwrap();
    let field = dataset.schema().field_named(b"record").unwrap().unwrap();
    let plan = dataset.prepare(&field).unwrap();
    let mut reader = plan.reader(2..3, 1, 4096).unwrap();
    let budget = input.memory_budget();
    let before = budget.snapshot();
    budget.set_limit(before.retained_bytes + 32 * 1024).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(error.context, "decoder workspace");
    assert_eq!(reader.next_entry(), 2);
    assert_eq!(budget.snapshot().retained_bytes, before.retained_bytes);
    budget.set_limit(before.limit_bytes).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 2..3);
    check_record(batch.row(0).unwrap().record(&field).unwrap(), 2);
    assert_eq!(codec.calls.get(), 2);
}
