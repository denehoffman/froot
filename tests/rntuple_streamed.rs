use froot::{ReadOptions, RecordView, RootFile, ScalarValue, Shape, io::MemorySource};

const PRODUCER: &[u8] = include_bytes!("fixtures/rntuple_streamed/producer.root");

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(196_608).unwrap(),
    )
    .unwrap()
}

fn scalar(record: RecordView<'_>, name: &[u8]) -> f64 {
    let field = record.field_named(name).unwrap().unwrap();
    let ScalarValue::F64(value) = record.scalar(&field).unwrap() else {
        panic!("wrong physics member type");
    };
    value
}

fn check_base(record: RecordView<'_>, unique_id: u32, bit: bool) {
    let base = record
        .record(&record.field_named(b"TObject").unwrap().unwrap())
        .unwrap();
    let id = base.field_named(b"fUniqueID").unwrap().unwrap();
    let bits = base.field_named(b"fBits").unwrap().unwrap();
    assert_eq!(base.u32(&id).unwrap(), unique_id);
    const PERSISTED: u32 = !(0x0100_0000 | 0x0200_0000);
    assert_eq!(
        base.u32(&bits).unwrap() & PERSISTED,
        if bit { 1 << 20 } else { 0 }
    );
}

fn check_values(record: RecordView<'_>, name: &[u8], i: f64) {
    let row = i as u32;
    let position = if name == b"p4" {
        check_base(record, 100 + row, row.is_multiple_of(2));
        assert_eq!(scalar(record, b"fE"), 10. * i + 0.75);
        let position = record
            .record(&record.field_named(b"fP").unwrap().unwrap())
            .unwrap();
        check_base(position, 200 + row, row % 3 == 1);
        position
    } else {
        check_base(record, 300 + row, !row.is_multiple_of(2));
        record
    };
    let expected = if name == b"p4" {
        [i + 0.125, -2. * i - 0.25, 3. * i + 0.5]
    } else {
        [-i - 0.5, i + 0.25, -3. * i - 0.125]
    };
    assert_eq!(
        [
            scalar(position, b"fX"),
            scalar(position, b"fY"),
            scalar(position, b"fZ")
        ],
        expected
    );
}

#[test]
fn reads_root_streamed_records_across_pages_and_clusters() {
    check_readback(PRODUCER);
}

fn check_readback(bytes: &[u8]) {
    let file = open(bytes);
    let keys = file.key_catalog();
    let dataset = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(dataset.entries(), 13);
    for (name, class, version) in [
        (&b"p4"[..], &b"TLorentzVector"[..], 4),
        (&b"v3"[..], &b"TVector3"[..], 3),
    ] {
        let field = dataset.schema().field_named(name).unwrap().unwrap();
        assert_eq!(field.shape(), Some(Shape::Record));
        let descriptor = dataset
            .fields()
            .find(|field| field.name.as_bytes() == name)
            .unwrap();
        assert_eq!(descriptor.type_name.as_bytes(), class);
        assert_eq!(descriptor.type_version, version);
        let plan = dataset.prepare(&field).unwrap();
        assert_eq!(plan.physical_columns().count(), 2);
        for (entries, cap) in [(0..13, 5), (3..11, 4), (1..3, 1)] {
            let mut reader = plan.reader(entries.clone(), cap, 2048).unwrap();
            let mut expected = entries;
            for batch in reader.batches() {
                let batch = batch.unwrap();
                let stored = batch.source_class().unwrap();
                assert_eq!(stored.name(), class);
                assert_eq!(u32::from(stored.version()), version);
                assert_eq!(stored.checksum(), descriptor.type_checksum);
                let values = batch.column(&field).unwrap().as_record().unwrap();
                for (row, entry) in batch.entry_range().enumerate() {
                    assert_eq!(Some(entry), expected.next());
                    check_values(values.row(row).unwrap(), name, entry as f64);
                }
            }
            assert!(expected.is_empty());
        }
    }
}

#[test]
fn writes_explicit_streamed_fields_from_record_batches() {
    use froot::{
        FieldValues, PrimitiveSlice, PrimitiveType, RNTupleFieldTarget, RNTupleInput,
        RNTupleStreamedClass, RNTupleWriteField, RNTupleWriteOptions, RNTupleWriter,
    };
    use std::io::Cursor;

    let source = open(PRODUCER);
    let keys = source.key_catalog();
    let ntuple = source
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let p4 = ntuple.schema().field_named(b"p4").unwrap().unwrap();
    let v3 = ntuple.schema().field_named(b"v3").unwrap().unwrap();
    let p4_plan = ntuple.prepare(&p4).unwrap();
    let v3_plan = ntuple.prepare(&v3).unwrap();
    let mut p4_read = p4_plan.reader(0..13, 3, 8192).unwrap();
    let mut v3_read = v3_plan.reader(0..13, 3, 8192).unwrap();
    let mut writer = RNTupleWriter::new_fields(
        Cursor::new(Vec::new()),
        b"events",
        &[
            RNTupleWriteField::Native(RNTupleFieldTarget {
                name: b"id",
                primitive: PrimitiveType::I32,
                dimensions: &[],
            }),
            RNTupleWriteField::Streamed {
                name: b"p4",
                class: RNTupleStreamedClass::TLorentzVector,
            },
            RNTupleWriteField::Streamed {
                name: b"v3",
                class: RNTupleStreamedClass::TVector3,
            },
        ],
        RNTupleWriteOptions::new(400_000, 2, 5).unwrap(),
    )
    .unwrap();
    assert_eq!(
        writer.schema().field_named(b"p4").unwrap().unwrap().shape(),
        Some(Shape::Record)
    );
    for (p4_batch, v3_batch) in p4_read.batches().zip(v3_read.batches()) {
        let p4_batch = p4_batch.unwrap();
        let v3_batch = v3_batch.unwrap();
        assert_eq!(p4_batch.entry_range(), v3_batch.entry_range());
        let ids: Vec<_> = p4_batch.entry_range().map(|entry| entry as i32).collect();
        let p4_values = p4_batch.column(&p4).unwrap().as_record().unwrap();
        let v3_values = v3_batch.column(&v3).unwrap().as_record().unwrap();
        if writer.entries() == 0 {
            let rejected = writer.append_columns(&[
                RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::I32(&ids))),
                RNTupleInput::Streamed(v3_values),
                RNTupleInput::Streamed(p4_values),
            ]);
            assert!(rejected.is_err());
            assert_eq!(writer.entries(), 0);
        }
        writer
            .append_columns(&[
                RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::I32(&ids))),
                RNTupleInput::Streamed(p4_values),
                RNTupleInput::Streamed(v3_values),
            ])
            .unwrap();
    }
    let output = writer.finish().unwrap().destination.into_inner();
    check_readback(&output);
    if let Some(path) = std::env::var_os("FROOT_RNTUPLE_STREAMED_OUTPUT") {
        std::fs::write(path, output).unwrap();
    }
}

#[test]
fn rejects_a_corrupt_streamed_body_before_returning_any_rows() {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let dataset = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let extent = dataset.cluster_groups()[0].page_list;
    let start = extent.offset as usize;
    let list = &PRODUCER[start..start + extent.stored_bytes as usize];
    let frame_end = |start: usize| {
        start
            + i64::from_le_bytes(list[start..start + 8].try_into().unwrap()).unsigned_abs() as usize
    };
    let locations = frame_end(16) + 12;
    let first_column = locations + 12;
    let p4_index = frame_end(first_column);
    let p4_bytes = frame_end(p4_index);
    let third_page = p4_bytes + 12 + 2 * 16;
    let physical =
        u64::from_le_bytes(list[third_page + 8..third_page + 16].try_into().unwrap()) as usize;
    let size =
        u32::from_le_bytes(list[third_page + 4..third_page + 8].try_into().unwrap()) as usize;

    // The third 24-byte page starts at byte 48. Change the version of the
    // second 64-byte object at byte 68 and reseal the physical page.
    let mut corrupted = PRODUCER.to_vec();
    let page = &mut corrupted[physical..physical + size + 8];
    assert_eq!(&page[20..22], &4u16.to_be_bytes());
    page[20..22].copy_from_slice(&5u16.to_be_bytes());
    let checksum = xxhash_rust::xxh3::xxh3_64(&page[..size]);
    page[size..].copy_from_slice(&checksum.to_le_bytes());

    let file = open(&corrupted);
    let keys = file.key_catalog();
    let dataset = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = dataset.schema().field_named(b"p4").unwrap().unwrap();
    let plan = dataset.prepare(&field).unwrap();
    let mut reader = plan.reader(0..3, 3, 8192).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, froot::ErrorKind::Unsupported);
    assert_eq!(error.object_context().unwrap().observed_version, Some(5));
    assert_eq!(error.offset, physical as u64 + 20);
    assert_eq!(error.read_context.unwrap().entries, Some(0..3));
    assert_eq!(reader.next_entry(), 0);
    assert!(reader.try_next_batch().unwrap().is_none());
}

#[test]
fn cancelled_streamed_writer_releases_its_pending_dictionary_and_codec_workspace() {
    use froot::{
        CancellationToken, ErrorKind, RNTupleStreamedClass, RNTupleWriteField, RNTupleWriteOptions,
        RNTupleWriter, WriterState,
    };
    use std::io::Cursor;

    let cancellation = CancellationToken::new();
    let mut writer = RNTupleWriter::new_fields(
        Cursor::new(Vec::new()),
        b"events",
        &[RNTupleWriteField::Streamed {
            name: b"v3",
            class: RNTupleStreamedClass::TVector3,
        }],
        RNTupleWriteOptions::new(196_608, 1, 1)
            .unwrap()
            .with_cancellation(cancellation.clone()),
    )
    .unwrap();
    let before = writer.accounting().retained_bytes;
    cancellation.cancel();
    let error = writer.flush().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Cancelled);
    assert!(matches!(writer.state(), WriterState::Failed));
    assert!(before - writer.accounting().retained_bytes > 1024);
    assert_eq!(
        writer.schema().field_named(b"v3").unwrap().unwrap().shape(),
        Some(Shape::Record)
    );
}

#[test]
fn unsupported_embedded_dictionary_keeps_the_native_field_readable() {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let dataset = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let extent = dataset.footer();
    let mut corrupted = PRODUCER.to_vec();
    let footer =
        &mut corrupted[extent.offset as usize..(extent.offset + extent.stored_bytes) as usize];
    let tag = b"TStreamerBasicType";
    let position = footer
        .windows(tag.len())
        .position(|bytes| bytes == tag)
        .unwrap();
    footer[position] = b'X';
    let checksum = footer.len() - 8;
    let digest = xxhash_rust::xxh3::xxh3_64(&footer[..checksum]);
    footer[checksum..].copy_from_slice(&digest.to_le_bytes());

    let file = open(&corrupted);
    let keys = file.key_catalog();
    let dataset = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let streamed = dataset.schema().field_named(b"p4").unwrap().unwrap();
    assert_eq!(
        dataset.prepare(&streamed).err().unwrap().kind,
        froot::ErrorKind::Unsupported
    );
    let native = dataset.schema().field_named(b"id").unwrap().unwrap();
    let plan = dataset.prepare(&native).unwrap();
    let mut reader = plan.reader(0..3, 3, 24).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.column(&native).unwrap().as_i32().unwrap(), &[0, 1, 2]);
}
