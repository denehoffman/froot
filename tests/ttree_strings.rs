use froot::io::MemorySource;
use froot::{
    DecoderRegistry, EncodeTarget, EncoderRegistry, ErrorKind, FileWriter, ReadOptions, RootFile,
    Shape, StringEncoding, WriteCompression, WriteOptions,
};
use std::io::Cursor;

const EVENTS: &[u8] = include_bytes!("fixtures/ttree_strings/events.root");

#[test]
fn discovers_and_projects_all_three_string_transports_as_bytes() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(2_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    for name in [b"std".as_slice(), b"root", b"leaf"] {
        let field = tree.schema().field_named(name).unwrap().unwrap();
        assert_eq!(field.shape(), Some(Shape::Bytes));
        let plan = tree.prepare(&field).unwrap();
        let mut reader = plan.reader(0..4, 4, 128).unwrap();
        let batch = reader.try_next_batch().unwrap().unwrap();
        let column = batch.column(plan.field()).unwrap().as_bytes().unwrap();
        assert_eq!(column.row(0).unwrap(), b"");
        assert_eq!(column.row(2).unwrap(), &[0x80, 0xff, 0xc3, 0x28]);
        assert_eq!(
            column.row(3).unwrap(),
            if name == b"leaf" {
                b"A".as_slice()
            } else {
                b"A\0\0Z"
            }
        );
    }
}

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(3_000_000).unwrap(),
    )
    .unwrap()
}

fn value(i: usize, cstring: bool) -> Vec<u8> {
    match i {
        0 => vec![],
        1 => b"plain".to_vec(),
        2 => vec![0x80, 0xff, 0xc3, 0x28],
        3 if cstring => b"A".to_vec(),
        3 => b"A\0\0Z".to_vec(),
        _ => (0..[254, 255, 256, 300][i - 4])
            .map(|j| (1 + j % 255) as u8)
            .collect(),
    }
}

fn verify_tree(bytes: &[u8], name: &[u8]) {
    let file = open(bytes);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(name).unwrap().unwrap();
    let prepared = tree.prepare(&field).unwrap();
    assert!(
        prepared
            .explain()
            .branches()
            .next()
            .unwrap()
            .uses_entry_offsets
    );
    let mut reader = prepared.reader(0..8, 5, 256).unwrap();
    let mut seen = 0;
    for batch in reader.batches() {
        let batch = batch.unwrap();
        let column = batch.column(prepared.field()).unwrap().as_bytes().unwrap();
        assert_eq!(column.offsets().last().copied(), Some(column.data().len()));
        for i in 0..batch.len() {
            let row = batch.row(i).unwrap();
            let expected = value(seen, name == b"leaf");
            assert_eq!(row.entry(), seen as u64);
            assert_eq!(row.bytes(prepared.field()).unwrap(), expected);
            match seen {
                1 => assert_eq!(column.utf8(i).unwrap(), "plain"),
                2 => assert_eq!(
                    row.utf8(prepared.field()).unwrap_err().kind,
                    ErrorKind::InvalidRequest
                ),
                _ => (),
            }
            seen += 1;
        }
    }
    assert_eq!(seen, 8);
}

fn verified_object(bytes: &[u8], key: &[u8]) {
    let file = open(bytes);
    let keys = file.key_catalog();
    let key = keys.key_latest(key).unwrap().unwrap();
    let plan = file
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let value = file.load_object(&plan).unwrap();
    let field = value.schema().field_named(b"value").unwrap().unwrap();
    assert_eq!(value.record().bytes(&field).unwrap(), b"A\0\0Z");
    assert_eq!(value.record().utf8(&field).unwrap(), "A\0\0Z");
}

#[test]
fn writes_class_and_leaf_strings_that_reopen_as_the_exact_bytes() {
    let file = open(EVENTS);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let output = std::env::var_os("FROOT_STRING_FIXTURE_OUTPUT").map(std::path::PathBuf::from);
    for (name, key, encoding) in [
        ("std", b"stdValue".as_slice(), StringEncoding::StdString),
        ("root", b"rootValue", StringEncoding::TString),
    ] {
        verify_tree(EVENTS, name.as_bytes());
        verified_object(EVENTS, key);
        let mut registry = EncoderRegistry::standard();
        registry.register_string(encoding, 300).unwrap();
        let options = WriteOptions::new(4_000_000, 3).unwrap().with_compression(
            if name == "root" && cfg!(feature = "zlib") {
                WriteCompression::Zlib { level: 4 }
            } else {
                WriteCompression::Raw
            },
        );
        let mut writer = FileWriter::new_record_tree(
            Cursor::new(Vec::new()),
            b"events",
            name.as_bytes(),
            EncodeTarget::string(encoding),
            &registry,
            options,
        )
        .unwrap();
        assert_eq!(
            writer.schema().field_at(0).unwrap().shape(),
            Some(Shape::Bytes)
        );
        let source = tree.schema().field_named(name.as_bytes()).unwrap().unwrap();
        let plan = tree.prepare(&source).unwrap();
        let mut reader = plan.reader(0..8, 3, 256).unwrap();
        for batch in reader.batches() {
            writer
                .append_records(batch.unwrap().record_columns().unwrap())
                .unwrap();
        }
        let bytes = writer.finish().unwrap().destination.into_inner();
        verify_tree(&bytes, name.as_bytes());
        if let Some(dir) = &output {
            std::fs::write(dir.join(format!("{name}-tree.root")), bytes).unwrap();
        }

        let mut writer = FileWriter::new_object(
            Cursor::new(Vec::new()),
            key,
            EncodeTarget::string(encoding),
            &registry,
            WriteOptions::new(4_000_000, 3).unwrap(),
        )
        .unwrap();
        writer.write_string(b"A\0\0Z").unwrap();
        let bytes = writer.finish().unwrap().destination.into_inner();
        verified_object(&bytes, key);
        if let Some(dir) = &output {
            std::fs::write(dir.join(format!("{name}-object.root")), bytes).unwrap();
        }
    }

    verify_tree(EVENTS, b"leaf");
    let mut writer = FileWriter::new_cstring_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"leaf",
        300,
        WriteOptions::new(4_000_000, 3).unwrap(),
    )
    .unwrap();
    assert_eq!(
        writer
            .append_strings(&[b"plain", b"A\0Z"])
            .unwrap_err()
            .kind,
        ErrorKind::InvalidRequest
    );
    assert_eq!(writer.entries(), 0);
    let values: Vec<_> = (0..8).map(|i| value(i, true)).collect();
    let borrowed: Vec<_> = values.iter().map(Vec::as_slice).collect();
    writer.append_strings(&borrowed).unwrap();
    let bytes = writer.finish().unwrap().destination.into_inner();
    verify_tree(&bytes, b"leaf");
    if let Some(dir) = output {
        std::fs::write(dir.join("leaf-tree.root"), bytes).unwrap();
    }
}

#[test]
fn malformed_value_extents_and_character_terminators_fail_before_publication() {
    for (name, marker, at, value) in [
        (b"std".as_slice(), b"\x07TBasket\x03std".as_slice(), 1, 4u8), // leaves a trailing byte
        (b"root", b"\x07TBasket\x04root", 1, 255u8), // cannot read the declared body
        (b"leaf", b"\x07TBasket\x04leaf", 2, 0u8),   // interior C terminator
    ] {
        let mut bytes = EVENTS.to_vec();
        let basket = bytes
            .windows(marker.len())
            .position(|window| window == marker)
            .unwrap()
            - 34;
        let key = u16::from_be_bytes(bytes[basket + 14..basket + 16].try_into().unwrap()) as usize;
        bytes[basket + key + at] = value;
        let file = open(&bytes);
        let keys = file.key_catalog();
        let tree = file
            .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let field = tree.schema().field_named(name).unwrap().unwrap();
        let plan = tree.prepare(&field).unwrap();
        let mut reader = plan.reader(0..8, 5, 256).unwrap();
        let error = reader.try_next_batch().err().unwrap();
        assert_eq!(error.kind, ErrorKind::Malformed);
        assert_eq!(error.read_context.unwrap().entries, Some(1..2));
        assert!(reader.try_next_batch().unwrap().is_none());
    }
}

#[test]
fn character_leaf_baskets_can_have_rows_and_zero_data_bytes() {
    let compression = if cfg!(feature = "zlib") {
        WriteCompression::Zlib { level: 4 }
    } else {
        WriteCompression::Raw
    };
    let options = WriteOptions::new(4_000_000, 2)
        .unwrap()
        .with_compression(compression);
    let mut writer =
        FileWriter::new_cstring_tree(Cursor::new(Vec::new()), b"events", b"leaf", 0, options)
            .unwrap();
    assert_eq!(
        writer.append_strings(&[b"not empty"]).unwrap_err().kind,
        ErrorKind::InvalidRequest
    );
    writer.append_strings(&[b"", b"", b""]).unwrap();
    let result = writer.finish().unwrap();
    assert_eq!(result.entries, 3);
    let bytes = result.destination.into_inner();
    let file = open(&bytes);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_at(0).unwrap();
    let plan = tree.prepare(&field).unwrap();
    assert_eq!(plan.explain().basket_count, 2);
    let batch = plan
        .reader(0..3, 3, 64)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let column = batch.column(plan.field()).unwrap().as_bytes().unwrap();
    assert_eq!(column.offsets(), &[0, 0, 0, 0]);
    assert!(column.data().is_empty());
}

#[test]
fn string_values_and_metadata_names_have_separate_constraints() {
    let mut registry = EncoderRegistry::standard();
    registry
        .register_string(StringEncoding::StdString, 12)
        .unwrap();
    let target = EncodeTarget::string(StringEncoding::StdString);
    let options = || WriteOptions::new(1_000_000, 2).unwrap();
    let error = FileWriter::new_record_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"bad\0name",
        target,
        &registry,
        options(),
    )
    .err()
    .unwrap();
    assert_eq!(error.error.kind, ErrorKind::InvalidRequest);
    assert!(error.destination.into_inner().is_empty());

    let mut writer = FileWriter::new_record_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"std",
        target,
        &registry,
        options(),
    )
    .unwrap();
    assert_eq!(
        writer
            .append_strings(&[b"good", b"0123456789abc"])
            .unwrap_err()
            .kind,
        ErrorKind::InvalidRequest
    );
    assert_eq!(writer.entries(), 0);
    let budget = writer.memory_budget();
    let basis = budget.snapshot();
    budget.set_limit(basis.retained_bytes).unwrap();
    let values: &[&[u8]] = &[b"\0", b"\xff"];
    assert_eq!(
        writer.append_strings(values).unwrap_err().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(writer.entries(), 0);
    assert_eq!(budget.snapshot().retained_bytes, basis.retained_bytes);
    budget.set_limit(basis.limit_bytes).unwrap();
    writer.append_strings(values).unwrap();
    assert_eq!(writer.finish().unwrap().entries, 2);
}

#[test]
fn automatic_metadata_policy_requires_a_string_codec_for_native_string_classes() {
    let file = open(EVENTS);
    let keys = file.key_catalog();
    let mut registry = DecoderRegistry::empty();
    registry.set_metadata_policy(froot::MetadataPolicy::Automatic);
    let key = keys.key_latest(b"rootValue").unwrap().unwrap();
    let error = file.prepare_object(&key, &registry).err().unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.context, "no exact decoder for custom-only class");
    assert_eq!(error.object_context().unwrap().source.name(), b"TString");

    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    for name in [b"std".as_slice(), b"root"] {
        let field = tree.schema().field_named(name).unwrap().unwrap();
        let error = tree.prepare_with_registry(&field, &registry).err().unwrap();
        assert_eq!(error.kind, ErrorKind::Unsupported);
        assert_eq!(error.context, "no exact decoder for custom-only class");
    }
}

#[test]
fn selected_strings_keep_the_original_bytes() -> Result<(), froot::Error> {
    let file = open(EVENTS);
    let tree = file.tree("events")?;
    let names = ["leaf", "root", "std"];
    let batch = tree
        .select(names)?
        .batches_for(&[0, 3, 7])?
        .next()
        .unwrap()?;
    for name in names {
        let column = batch.branch_column(name)?.as_bytes()?;
        for (row, &entry) in batch.entries().iter().enumerate() {
            assert_eq!(column.row(row)?, value(entry as usize, name == "leaf"));
        }
    }
    Ok(())
}
