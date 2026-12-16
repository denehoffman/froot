use froot::io::MemorySource;
use froot::{
    DecodeTransport, DecoderRegistry, EncodeTarget, EncodeTransport, EncoderRegistry, ErrorKind,
    FileWriter, PrimitiveSlice, PrimitiveType, ReadOptions, RootFile, ScalarValue, Shape,
    WriteCompression, WriteOptions,
};
use std::io::Cursor;

const EVENTS: &[u8] = include_bytes!("fixtures/ttree_vectors/events.root");

#[test]
fn reads_primitive_vectors_from_root_branch_elements() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(2_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"i32").unwrap().unwrap();
    assert_eq!(field.shape(), Some(Shape::Sequence));
    assert_eq!(field.sequence_primitive(), Some(PrimitiveType::I32));
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..3, 3, 256).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    let column = batch
        .column(plan.field())
        .unwrap()
        .as_primitive_sequence()
        .unwrap();
    assert_eq!(column.offsets(), &[0, 0, 3, 9]);
    assert_eq!(
        column.row(1).unwrap().values(),
        PrimitiveSlice::I32(&[i32::MAX, 0, 1])
    );
}

const PROFILES: &[(&str, PrimitiveType)] = &[
    ("bool", PrimitiveType::Bool),
    ("i8", PrimitiveType::I8),
    ("u8", PrimitiveType::U8),
    ("i16", PrimitiveType::I16),
    ("u16", PrimitiveType::U16),
    ("i32", PrimitiveType::I32),
    ("u32", PrimitiveType::U32),
    ("i64", PrimitiveType::I64),
    ("u64", PrimitiveType::U64),
    ("f32", PrimitiveType::F32),
    ("f64", PrimitiveType::F64),
];

fn row_length(entry: usize) -> usize {
    entry * 3 % 7
}

fn expected(kind: PrimitiveType, row: usize, item: usize) -> ScalarValue {
    let slot = (row + item) % 6;
    match kind {
        PrimitiveType::Bool => ScalarValue::Bool(!slot.is_multiple_of(2)),
        PrimitiveType::I8 => ScalarValue::I8([i8::MIN, i8::MAX, 0, 1, 42, 17][slot]),
        PrimitiveType::U8 => ScalarValue::U8([u8::MIN, u8::MAX, 0, 1, 42, 17][slot]),
        PrimitiveType::I16 => ScalarValue::I16([i16::MIN, i16::MAX, 0, 1, 42, 17][slot]),
        PrimitiveType::U16 => ScalarValue::U16([u16::MIN, u16::MAX, 0, 1, 42, 17][slot]),
        PrimitiveType::I32 => ScalarValue::I32([i32::MIN, i32::MAX, 0, 1, 42, 17][slot]),
        PrimitiveType::U32 => ScalarValue::U32([u32::MIN, u32::MAX, 0, 1, 42, 17][slot]),
        PrimitiveType::I64 => ScalarValue::I64([i64::MIN, i64::MAX, 0, 1, 42, 17][slot]),
        PrimitiveType::U64 => ScalarValue::U64([u64::MIN, u64::MAX, 0, 1, 42, 17][slot]),
        PrimitiveType::F32 => ScalarValue::F32(f32::from_bits(
            [
                0, 0x80000000, 0x7f800000, 0xff800000, 0x7fc12345, 0x3fa00000,
            ][slot],
        )),
        PrimitiveType::F64 => ScalarValue::F64(f64::from_bits(
            [
                0,
                0x8000000000000000,
                0x7ff0000000000000,
                0xfff0000000000000,
                0x7ff8123456789abc,
                0x3ff4000000000000,
            ][slot],
        )),
    }
}

fn compare(values: PrimitiveSlice<'_>, kind: PrimitiveType, row: usize) {
    assert_eq!(values.kind(), kind);
    assert_eq!(values.len(), row_length(row));
    for index in 0..values.len() {
        let value = values.get(index).unwrap();
        match (value, expected(kind, row, index)) {
            (ScalarValue::F32(a), ScalarValue::F32(b)) => assert_eq!(a.to_bits(), b.to_bits()),
            (ScalarValue::F64(a), ScalarValue::F64(b)) => assert_eq!(a.to_bits(), b.to_bits()),
            (a, b) => assert_eq!(a, b),
        }
    }
}

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(4_000_000).unwrap(),
    )
    .unwrap()
}

fn verify_tree(bytes: &[u8], field_name: &[u8], kind: PrimitiveType) {
    let file = open(bytes);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(field_name).unwrap().unwrap();
    assert_eq!(field.shape(), Some(Shape::Sequence));
    assert_eq!(field.element_shape(), Some(Shape::Primitive(kind)));
    assert_eq!(
        tree.prepare_with_registry(&field, &DecoderRegistry::empty())
            .err()
            .unwrap()
            .kind,
        ErrorKind::Unsupported
    );
    let plan = tree.prepare(&field).unwrap();
    assert_eq!(plan.transport(), Some(DecodeTransport::Objectwise));
    assert!(plan.explain().branches().next().unwrap().uses_entry_offsets);
    let mut reader = plan.reader(0..13, 6, 256).unwrap();
    let mut row = 0;
    for batch in reader.batches() {
        let batch = batch.unwrap();
        assert_eq!(batch.entry_range().start, row as u64);
        let column = batch
            .column(plan.field())
            .unwrap()
            .as_primitive_sequence()
            .unwrap();
        assert_eq!(column.len(), batch.len());
        for i in 0..batch.len() {
            compare(column.row(i).unwrap().values(), kind, row);
            row += 1;
        }
    }
    assert_eq!(row, 13);
}

fn verify_object(bytes: &[u8], name: &[u8], kind: PrimitiveType) {
    let file = open(bytes);
    let keys = file.key_catalog();
    let key = keys.key_latest(name).unwrap().unwrap();
    let plan = file
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let value = file.load_object(&plan).unwrap();
    let field = value.schema().field_named(b"values").unwrap().unwrap();
    compare(
        value.record().primitive_sequence(&field).unwrap().values(),
        kind,
        12,
    );
}

#[test]
fn exact_values_in_pinned_root_vectors_and_standalone_keys() {
    for &(name, kind) in PROFILES {
        verify_tree(EVENTS, name.as_bytes(), kind);
        verify_tree(EVENTS, format!("{name}_default").as_bytes(), kind);
        verify_object(EVENTS, name.as_bytes(), kind);
    }
}

#[test]
fn vector_writer_round_trips_all_qualified_primitive_families() {
    let file = open(EVENTS);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    for &(name, kind) in PROFILES {
        let name = name.as_bytes();
        let input = tree.schema().field_named(name).unwrap().unwrap();
        let plan = tree.prepare(&input).unwrap();
        let mut registry = EncoderRegistry::standard();
        registry.register_primitive_vector(kind, 6).unwrap();
        let target = EncodeTarget::primitive_vector(kind);
        let compression = if kind == PrimitiveType::I32 && cfg!(feature = "zlib") {
            WriteCompression::Zlib { level: 4 }
        } else {
            WriteCompression::Raw
        };
        let options = WriteOptions::new(4_000_000, 4)
            .unwrap()
            .with_compression(compression);
        let mut writer = FileWriter::new_record_tree(
            Cursor::new(Vec::new()),
            b"events",
            name,
            target,
            &registry,
            options,
        )
        .unwrap();
        assert_eq!(
            writer.schema().field_at(0).unwrap().shape(),
            Some(Shape::Sequence)
        );
        let mut reader = plan.reader(0..13, 5, 256).unwrap();
        for batch in reader.batches() {
            let batch = batch.unwrap();
            writer
                .append_records(batch.record_columns().unwrap())
                .unwrap();
        }
        let output = writer.finish().unwrap();
        assert_eq!(output.entries, 13);
        let bytes = output.destination.into_inner();
        verify_tree(&bytes, name, kind);
        let path = std::env::var_os("FROOT_VECTOR_FIXTURE_OUTPUT").map(std::path::PathBuf::from);
        if let Some(path) = &path {
            std::fs::write(
                path.join(format!("{}-tree.root", String::from_utf8_lossy(name))),
                bytes,
            )
            .unwrap();
        }

        let object = keys.key_latest(name).unwrap().unwrap();
        let object = file
            .prepare_object(&object, &DecoderRegistry::standard())
            .unwrap();
        let object = file.load_object(&object).unwrap();
        let options = WriteOptions::new(4_000_000, 4).unwrap();
        let mut writer =
            FileWriter::new_object(Cursor::new(Vec::new()), name, target, &registry, options)
                .unwrap();
        writer.write_object(object.record()).unwrap();
        let bytes = writer.finish().unwrap().destination.into_inner();
        verify_object(&bytes, name, kind);
        if let Some(path) = path {
            std::fs::write(
                path.join(format!("{}-object.root", String::from_utf8_lossy(name))),
                bytes,
            )
            .unwrap();
        }
    }
}

#[test]
fn bounds_direct_input_and_keeps_budget_refusal_retryable() {
    let mut registry = EncoderRegistry::standard();
    registry
        .register_primitive_vector(PrimitiveType::I32, 3)
        .unwrap();
    let target = EncodeTarget::primitive_vector(PrimitiveType::I32);
    let unsupported = EncodeTarget {
        transport: EncodeTransport::Split,
        ..target
    };
    let error = FileWriter::new_record_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"i32",
        unsupported,
        &registry,
        WriteOptions::new(4_000_000, 4).unwrap(),
    )
    .err()
    .unwrap();
    assert_eq!(error.error.kind, ErrorKind::Unsupported);
    assert!(error.destination.into_inner().is_empty());
    let compression = if cfg!(feature = "zlib") {
        WriteCompression::Zlib { level: 4 }
    } else {
        WriteCompression::Raw
    };
    let options = WriteOptions::new(4_000_000, 4)
        .unwrap()
        .with_compression(compression);
    let mut writer = FileWriter::new_record_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"i32",
        target,
        &registry,
        options,
    )
    .unwrap();
    assert_eq!(
        writer
            .append_primitive_vectors(&[
                PrimitiveSlice::I32(&[5]),
                PrimitiveSlice::I32(&[0, 1, 2, 3])
            ])
            .unwrap_err()
            .kind,
        ErrorKind::InvalidRequest
    );
    let budget = writer.memory_budget();
    let live = budget.snapshot().retained_bytes;
    budget.set_limit(live).unwrap();
    let rows = [PrimitiveSlice::I32(&[]), PrimitiveSlice::I32(&[7, 9])];
    assert_eq!(
        writer.append_primitive_vectors(&rows).unwrap_err().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(writer.entries(), 0);
    assert_eq!(budget.snapshot().retained_bytes, live);
    budget.set_limit(4_000_000).unwrap();
    writer.append_primitive_vectors(&rows).unwrap();
    let bytes = writer.finish().unwrap().destination.into_inner();
    let file = open(&bytes);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_at(0).unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..2, 4, 256).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    let values = batch
        .column(plan.field())
        .unwrap()
        .as_primitive_sequence()
        .unwrap();
    assert_eq!(values.offsets(), &[0, 0, 2]);
    assert_eq!(values.values(), PrimitiveSlice::I32(&[7, 9]));
}

#[test]
fn malformed_vector_counts_and_transports_do_not_publish_rows() {
    for (relative_offset, replacement, kind) in [
        (4, &[0x40, 0x0a][..], ErrorKind::Unsupported),
        (6, &[0x7f, 0xff, 0xff, 0xff][..], ErrorKind::Malformed),
    ] {
        let mut bytes = EVENTS.to_vec();
        let marker = b"\x07TBasket\x03i32";
        let basket = bytes
            .windows(marker.len())
            .position(|window| window == marker)
            .unwrap()
            - 34;
        let key = u16::from_be_bytes(bytes[basket + 14..basket + 16].try_into().unwrap()) as usize;
        let at = basket + key + relative_offset;
        bytes[at..at + replacement.len()].copy_from_slice(replacement);
        let file = open(&bytes);
        let keys = file.key_catalog();
        let tree = file
            .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let field = tree.schema().field_named(b"i32").unwrap().unwrap();
        let plan = tree.prepare(&field).unwrap();
        let mut reader = plan.reader(0..13, 5, 256).unwrap();
        let error = reader.try_next_batch().err().unwrap();
        assert_eq!(error.kind, kind);
        assert_eq!(error.read_context.unwrap().entries, Some(0..1));
        assert!(reader.try_next_batch().unwrap().is_none());
    }
}

#[test]
fn projected_vector_buffers_keep_their_owner_charge_and_retry_at_the_same_entry() {
    let file = open(EVENTS);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let fields = [b"i32".as_slice(), b"f64_default"]
        .map(|name| tree.schema().field_named(name).unwrap().unwrap());
    let plan = tree.prepare_projection(&fields).unwrap();
    let projected = plan.schema().field_at(1).unwrap();
    let mut reader = plan.reader(0..13, 4, 256).unwrap();
    let budget = file.memory_budget();
    let limit = budget.snapshot().limit_bytes;
    let baseline = budget.snapshot().retained_bytes;
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert!(
        batch
            .source_field_for(&projected)
            .unwrap()
            .schema()
            .same_dataset(tree.schema())
    );
    compare(
        batch
            .row(1)
            .unwrap()
            .primitive_sequence(&projected)
            .unwrap()
            .values(),
        PrimitiveType::F64,
        1,
    );
    let live = budget.snapshot().retained_bytes;
    assert!(live > baseline);
    budget.set_limit(live).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(error.read_context.unwrap().entries, Some(4..5));
    assert_eq!(budget.snapshot().retained_bytes, live);
    drop(batch);
    assert_eq!(budget.snapshot().retained_bytes, baseline);
    budget.set_limit(limit).unwrap();
    assert_eq!(
        reader.try_next_batch().unwrap().unwrap().entry_range(),
        4..8
    );
}

#[test]
fn embedded_vector_codecs_resolve_the_child_through_the_registry() {
    static MEMBERS: &[froot::MemberDeclaration] = &[
        froot::MemberDeclaration::scalar(b"tag", b"", PrimitiveType::I32),
        froot::MemberDeclaration::primitive_vector(b"items", b"", PrimitiveType::I32),
    ];
    static DECLARATION: froot::ClassDeclaration =
        froot::ClassDeclaration::new(b"VectorRecord", 1, 1750610613, MEMBERS);
    let file = open(EVENTS);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"record").unwrap().unwrap();
    let mut decoders = DecoderRegistry::empty();
    decoders.set_metadata_policy(froot::MetadataPolicy::Automatic);
    let missing = file.prepare_object(&key, &decoders).err().unwrap();
    assert_eq!(missing.kind, ErrorKind::Unsupported);
    assert_eq!(
        missing.object_context().unwrap().source.name(),
        b"vector<int>"
    );
    let plan = file
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let source = file.load_object(&plan).unwrap();

    let mut encoders = EncoderRegistry::standard();
    encoders
        .register_conventional(&DECLARATION, &[], froot::RegistrationPolicy::RejectConflict)
        .unwrap();
    let target = EncodeTarget::objectwise(b"VectorRecord", 1);
    let options = || WriteOptions::new(4_000_000, 4).unwrap();
    let missing = FileWriter::new_object(
        Cursor::new(Vec::new()),
        b"record",
        target,
        &encoders,
        options(),
    )
    .err()
    .unwrap();
    assert_eq!(missing.error.kind, ErrorKind::Unsupported);
    assert!(missing.destination.into_inner().is_empty());
    encoders
        .register_primitive_vector(PrimitiveType::I32, 3)
        .unwrap();
    let mut writer = FileWriter::new_object(
        Cursor::new(Vec::new()),
        b"record",
        target,
        &encoders,
        options(),
    )
    .unwrap();
    writer.write_object(source.record()).unwrap();
    let bytes = writer.finish().unwrap().destination.into_inner();
    let reopened = open(&bytes);
    let keys = reopened.key_catalog();
    let key = keys.key_latest(b"record").unwrap().unwrap();
    let plan = reopened
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let value = reopened.load_object(&plan).unwrap();
    let record = value.record();
    let tag = record.field_named(b"tag").unwrap().unwrap();
    assert_eq!(record.scalar(&tag).unwrap(), ScalarValue::I32(17));
    let child = record
        .record(&record.field_named(b"items").unwrap().unwrap())
        .unwrap();
    let field = child.field_named(b"values").unwrap().unwrap();
    assert_eq!(
        child.primitive_sequence(&field).unwrap().values(),
        PrimitiveSlice::I32(&[31, -7, 88])
    );
    if let Some(output) = std::env::var_os("FROOT_VECTOR_FIXTURE_OUTPUT") {
        std::fs::write(std::path::PathBuf::from(output).join("record.root"), bytes).unwrap();
    }
}

#[cfg(any(unix, windows))]
#[test]
fn skim_primitive_vector_branches_without_declaring_element_types()
-> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::var_os("FROOT_VECTOR_FIXTURE_OUTPUT");
    let path = match &output {
        Some(dir) => std::path::PathBuf::from(dir).join("skim.root"),
        None => std::env::temp_dir().join(format!("froot-{}-vector-skim.root", std::process::id())),
    };
    let source = open(EVENTS);
    let tree = source.tree("events")?;
    let mut writer = froot::PathWriter::create(&path, WriteOptions::new(4_000_000, 4)?)?;
    let mut skim = writer.create_tree("events", tree.schema())?;
    for row in tree.rows()? {
        skim.append(&row?)?;
    }
    writer.finish()?;
    let bytes = std::fs::read(&path)?;
    if output.is_none() {
        std::fs::remove_file(&path)?;
    }
    for &(name, kind) in PROFILES {
        verify_tree(&bytes, name.as_bytes(), kind);
        verify_tree(&bytes, format!("{name}_default").as_bytes(), kind);
    }
    Ok(())
}
