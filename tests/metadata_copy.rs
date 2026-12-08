use froot::{
    DecoderRegistry, EncodeTarget, EncoderRegistry, ErrorKind, KeyCopyOptions, KeyCycle,
    MultiFileWriter, PrimitiveSlice, PrimitiveType, ReadOptions, RootFile, ScalarValue,
    WriteCompression, WriteOptions, io::MemorySource,
};
use std::io::Cursor;

fn open<T: AsRef<[u8]>>(data: T) -> RootFile<MemorySource<T>> {
    RootFile::from_source(
        MemorySource::new(data),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap()
}

fn profiles() -> impl Iterator<Item = (WriteCompression, &'static str)> {
    [
        (WriteCompression::Raw, "raw"),
        (WriteCompression::Zlib { level: 4 }, "zlib"),
    ]
    .into_iter()
    .filter(|(_, profile)| *profile == "raw" || cfg!(feature = "zlib"))
}

fn output_writer(compression: WriteCompression) -> MultiFileWriter<Cursor<Vec<u8>>> {
    MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(2_000_000, 4)
            .unwrap()
            .with_compression(compression),
    )
    .unwrap()
}

fn oracle_output(name: &str, bytes: &[u8]) {
    if let Some(dir) = std::env::var_os("FROOT_METADATA_COPY_OUTPUT") {
        std::fs::write(std::path::PathBuf::from(dir).join(name), bytes).unwrap();
    }
}

#[test]
fn copying_rejects_unqualified_user_info_status_bits() {
    let original = include_bytes!("fixtures/ttree_user_info/events.root");
    for (name, expected_uid) in [(b"ordered info".as_slice(), 712u32), (b"duplicate", 101)] {
        let mut bytes = original.to_vec();
        let name_at = bytes
            .windows(name.len())
            .position(|window| window == name)
            .unwrap();
        let bits_at = name_at - 5;
        assert_eq!(&bytes[bits_at - 4..bits_at], &expected_uid.to_be_bytes());
        bytes[bits_at] |= 0x04;
        let file = open(bytes);
        let keys = file.key_catalog();
        let tree = file
            .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let metadata = tree.load_user_info().unwrap().unwrap();
        let mut writer = output_writer(WriteCompression::Raw);
        let dataset = writer
            .add_scalar_tree(&writer.root(), b"events", b"x", PrimitiveType::I32)
            .unwrap();
        let error = writer
            .copy_user_info_selected(&dataset, &metadata, &[0], &EncoderRegistry::standard())
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidRequest);
        assert_eq!(error.context, "unqualified UserInfo TObject status bits");
    }
}

#[test]
fn copying_user_info_preserves_links_and_refuses_an_unavailable_target() {
    for (compression, profile) in profiles() {
        check_user_info_copies(compression, profile);
    }
}

fn check_user_info_copies(compression: WriteCompression, profile: &str) {
    let source = open(include_bytes!("fixtures/ttree_user_info/parameters.root").as_slice());
    let keys = source.key_catalog();
    let numeric = source
        .open_tree(&keys.key_latest(b"numeric").unwrap().unwrap())
        .unwrap();
    let metadata = numeric.load_user_info().unwrap().unwrap();
    let mixed = source
        .open_tree(&keys.key_latest(b"mixed").unwrap().unwrap())
        .unwrap();
    let unavailable = mixed.load_user_info().unwrap().unwrap();
    let cases = open(include_bytes!("fixtures/ttree_user_info/events.root").as_slice());
    let case_keys = cases.key_catalog();
    let events = cases
        .open_tree(&case_keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let events_info = events.load_user_info().unwrap().unwrap();
    let mut writer = output_writer(compression);
    let root = writer.root();
    let dataset = writer
        .add_scalar_tree(&root, b"copied", b"value", PrimitiveType::I32)
        .unwrap();
    writer
        .append_scalars(&dataset, PrimitiveSlice::I32(&[42]))
        .unwrap();
    let registry = EncoderRegistry::standard();
    writer
        .copy_user_info(&dataset, Some(&metadata), &registry)
        .unwrap();
    assert_eq!(
        writer
            .copy_user_info(&dataset, Some(&unavailable), &registry)
            .unwrap_err()
            .kind,
        ErrorKind::Unsupported
    );
    let selected = writer
        .add_scalar_tree(&root, b"selected", b"value", PrimitiveType::I32)
        .unwrap();
    writer
        .copy_user_info_selected(&selected, &metadata, &[8, 0, 2], &registry)
        .unwrap();
    let subset = writer
        .add_scalar_tree(&root, b"subset", b"value", PrimitiveType::I32)
        .unwrap();
    writer
        .copy_user_info_selected(&subset, &events_info, &[0, 1, 2, 3], &registry)
        .unwrap();
    assert_eq!(
        writer
            .copy_user_info_selected(&subset, &events_info, &[9], &registry)
            .unwrap_err()
            .kind,
        ErrorKind::InvalidRequest,
    );
    let empty = writer
        .add_scalar_tree(&root, b"empty", b"value", PrimitiveType::I32)
        .unwrap();
    writer
        .copy_user_info_selected(&empty, &metadata, &[], &registry)
        .unwrap();
    let absent = writer
        .add_scalar_tree(&root, b"absent", b"value", PrimitiveType::I32)
        .unwrap();
    writer
        .copy_user_info(&absent, Some(&metadata), &registry)
        .unwrap();
    writer.copy_user_info(&absent, None, &registry).unwrap();

    let bytes = writer.finish().unwrap().destination.into_inner();
    let file = open(&bytes);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"copied").unwrap().unwrap())
        .unwrap();
    let copied = tree.load_user_info().unwrap().unwrap();
    assert_eq!(copied.len(), metadata.len());
    for (left, right) in copied.entries().zip(metadata.entries()) {
        assert_eq!(left.name_bytes(), right.name_bytes());
        assert_eq!(left.option_bytes(), right.option_bytes());
    }
    assert!(
        copied
            .entry(0)
            .unwrap()
            .same_target(copied.entry(8).unwrap())
    );
    let tree = file
        .open_tree(&keys.key_latest(b"selected").unwrap().unwrap())
        .unwrap();
    let selected = tree.load_user_info().unwrap().unwrap();
    assert_eq!(selected.len(), 3);
    assert_eq!(selected.entry(0).unwrap().option_bytes(), b"alias");
    assert_eq!(selected.entry(1).unwrap().option_bytes(), b"parameter");
    assert!(
        selected
            .entry(0)
            .unwrap()
            .same_target(selected.entry(1).unwrap())
    );
    let subset = file
        .open_tree(&keys.key_latest(b"subset").unwrap().unwrap())
        .unwrap();
    let subset = subset.load_user_info().unwrap().unwrap();
    assert_eq!(subset.unique_id(), 712);
    assert_eq!(subset.status_bits(), 1 << 17);
    assert_eq!(
        subset.entry(1).unwrap().name_bytes(),
        Some(b"A\0\x80\xffZ".as_slice())
    );
    assert!(
        subset
            .entry(0)
            .unwrap()
            .same_target(subset.entry(2).unwrap())
    );
    assert!(
        !subset
            .entry(0)
            .unwrap()
            .same_target(subset.entry(3).unwrap())
    );
    let empty = file
        .open_tree(&keys.key_latest(b"empty").unwrap().unwrap())
        .unwrap();
    assert!(empty.load_user_info().unwrap().unwrap().is_empty());
    let absent = file
        .open_tree(&keys.key_latest(b"absent").unwrap().unwrap())
        .unwrap();
    assert!(absent.load_user_info().unwrap().is_none());
    oracle_output(&format!("userinfo-{profile}.root"), &bytes);
}

#[test]
fn copying_a_key_preserves_payload_identity_when_the_key_is_renamed() {
    let source = open(include_bytes!("fixtures/ttree_user_info/parameters.root").as_slice());
    let keys = source.key_catalog();
    let key = keys.key_latest(b"parameter-key").unwrap().unwrap();
    let decoder = DecoderRegistry::standard();
    let encoder = EncoderRegistry::standard();
    let plan = source.prepare_object(&key, &decoder).unwrap();
    let value = source.load_object(&plan).unwrap();

    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(2_000_000, 4).unwrap(),
    )
    .unwrap();
    let directory = writer.add_directory(&writer.root(), b"copied").unwrap();
    writer
        .copy_object(
            &directory,
            &key,
            &value,
            KeyCopyOptions::default(),
            &encoder,
        )
        .unwrap();
    writer
        .copy_object(
            &writer.root(),
            &key,
            &value,
            KeyCopyOptions {
                name: Some(b"renamed"),
                ..Default::default()
            },
            &encoder,
        )
        .unwrap();
    let output = open(writer.finish().unwrap().destination.into_inner());
    let root = output.root_directory();
    let renamed = root.key_exact(b"renamed", key.cycle()).unwrap().unwrap();
    assert_eq!(renamed.title(), key.title());
    assert_eq!(renamed.class_name(), b"TParameter<long>");
    let plan = output.prepare_object(&renamed, &decoder).unwrap();
    let parameter = output.load_object(&plan).unwrap();
    let record = parameter.record();
    assert_eq!(
        record
            .bytes(&record.field_named(b"fName").unwrap().unwrap())
            .unwrap(),
        b"long\xfe"
    );
    assert_eq!(
        record
            .scalar(&record.field_named(b"fVal").unwrap().unwrap())
            .unwrap(),
        ScalarValue::I64(-((1i64 << 45) + 9))
    );
    let dir = root
        .open_directory(&root.key_latest(b"copied").unwrap().unwrap())
        .unwrap();
    let preserved = dir
        .key_exact(b"parameter-key", key.cycle())
        .unwrap()
        .unwrap();
    assert_eq!(preserved.class_name(), key.class_name());
    assert_eq!(preserved.title(), key.title());
    let nested_plan = dir.prepare_object(&preserved, &decoder).unwrap();
    let nested = dir.load_object(&nested_plan).unwrap();
    assert_eq!(nested.source_class().name(), b"TParameter<long>");
}

#[test]
fn copying_a_kept_named_key_and_converting_a_physics_record() {
    let source = open(include_bytes!("fixtures/root_keys/directories.root").as_slice());
    let root = source.root_directory();
    let key = root.key_exact(b"same", 2).unwrap().unwrap();
    assert!(key.is_kept());
    let decoder = DecoderRegistry::standard();
    let mut encoder = EncoderRegistry::standard();
    encoder
        .register_primitive_vector(PrimitiveType::I32, 6)
        .unwrap();
    let value = root
        .load_object(&root.prepare_object(&key, &decoder).unwrap())
        .unwrap();
    let nested = root
        .open_directory(&root.key_latest(b"nested").unwrap().unwrap())
        .unwrap();
    let nested_key = nested.key_exact(b"same", 1).unwrap().unwrap();
    let nested_value = nested
        .load_object(&nested.prepare_object(&nested_key, &decoder).unwrap())
        .unwrap();
    let physics = open(include_bytes!("fixtures/physics/physics.root").as_slice());
    let physics_keys = physics.key_catalog();
    let vector_key = physics_keys.key_latest(b"p4").unwrap().unwrap();
    let vector = physics
        .load_object(&physics.prepare_object(&vector_key, &decoder).unwrap())
        .unwrap();
    let input = vector.record();
    let momentum = input
        .record(&input.field_named(b"fP").unwrap().unwrap())
        .unwrap();
    let vectors = open(include_bytes!("fixtures/ttree_vectors/events.root").as_slice());
    let vector_keys = vectors.key_catalog();
    let ints_key = vector_keys.key_latest(b"i32").unwrap().unwrap();
    let ints = vectors
        .load_object(&vectors.prepare_object(&ints_key, &decoder).unwrap())
        .unwrap();
    let renamed = KeyCopyOptions {
        name: Some(b"renamed"),
        title: Some(b"rewritten\xff"),
        cycle: Some(KeyCycle::Exact(2)),
        ..Default::default()
    };
    let conversion = KeyCopyOptions {
        name: Some(b"converted"),
        cycle: Some(KeyCycle::Exact(7)),
        conversion: Some((EncodeTarget::objectwise(b"TVector3", 3), momentum)),
        ..Default::default()
    };
    for (compression, profile) in profiles() {
        let mut writer = output_writer(compression);
        let root = writer.root();
        let output = writer.add_directory(&root, b"output").unwrap();
        assert_eq!(
            writer
                .copy_object(&output, &key, &nested_value, Default::default(), &encoder)
                .unwrap_err()
                .kind,
            ErrorKind::InvalidHandle,
        );
        assert_eq!(
            writer
                .copy_object(
                    &root,
                    &vector_key,
                    &vector,
                    conversion,
                    &EncoderRegistry::empty()
                )
                .unwrap_err()
                .kind,
            ErrorKind::Unsupported,
        );
        writer
            .copy_object(&output, &key, &value, Default::default(), &encoder)
            .unwrap();
        writer
            .copy_object(&root, &key, &value, renamed, &encoder)
            .unwrap();
        writer
            .copy_object(
                &output,
                &nested_key,
                &nested_value,
                Default::default(),
                &encoder,
            )
            .unwrap();
        writer
            .copy_object(&root, &vector_key, &vector, conversion, &encoder)
            .unwrap();
        writer
            .copy_object(&root, &ints_key, &ints, Default::default(), &encoder)
            .unwrap();
        assert_eq!(
            writer
                .copy_object(&output, &key, &value, Default::default(), &encoder)
                .unwrap_err()
                .kind,
            ErrorKind::InvalidRequest,
        );
        // Changing a tree's declarations must retain already-written object declarations.
        let dataset = writer
            .add_scalar_tree(&root, b"events", b"value", PrimitiveType::I32)
            .unwrap();
        let mut info = froot::UserInfoBuilder::new(b"staged info");
        let text = info.add_string(b"temporary declaration").unwrap();
        info.push(&text, b"").unwrap();
        writer.set_user_info(&dataset, Some(&info)).unwrap();
        writer.set_user_info(&dataset, None).unwrap();
        let bytes = writer.finish().unwrap().destination.into_inner();
        let file = open(&bytes);
        let root = file.root_directory();
        let output = root
            .open_directory(&root.key_latest(b"output").unwrap().unwrap())
            .unwrap();
        assert_eq!(
            output.key_exact(b"same", 1).unwrap().unwrap().title(),
            b"nested value"
        );
        assert_eq!(
            output.key_latest(b"same").unwrap().unwrap().stored_cycle(),
            -2
        );
        let key = root.key_exact(b"renamed", 2).unwrap().unwrap();
        assert_eq!(key.title(), b"rewritten\xff");
        let named = root
            .load_object(&root.prepare_object(&key, &decoder).unwrap())
            .unwrap();
        let record = named.record();
        assert_eq!(
            record
                .bytes(&record.field_named(b"fName").unwrap().unwrap())
                .unwrap(),
            b"payload-internal-name"
        );
        assert_eq!(
            record
                .bytes(&record.field_named(b"fTitle").unwrap().unwrap())
                .unwrap(),
            b"root second"
        );
        let converted = root.key_exact(b"converted", 7).unwrap().unwrap();
        assert_eq!(converted.class_name(), b"TVector3");
        let vector = root
            .load_object(&root.prepare_object(&converted, &decoder).unwrap())
            .unwrap();
        assert_eq!(
            vector
                .record()
                .f64(&vector.record().field_named(b"fX").unwrap().unwrap())
                .unwrap(),
            1.25
        );
        let key = root.key_latest(b"i32").unwrap().unwrap();
        let values = root
            .load_object(&root.prepare_object(&key, &decoder).unwrap())
            .unwrap();
        let values = values.record();
        let field = values.field_named(b"values").unwrap().unwrap();
        assert_eq!(
            values.primitive_sequence(&field).unwrap().values(),
            PrimitiveSlice::I32(&[i32::MIN])
        );
        oracle_output(&format!("keys-{profile}.root"), &bytes);
    }
}
