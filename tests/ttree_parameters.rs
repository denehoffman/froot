use froot::{
    DecoderRegistry, EncoderRegistry, ErrorKind, KeyCopyOptions, LoadedObject, MultiFileWriter,
    ObjectAvailability, PrimitiveType, ReadOptions, RootFile, ScalarValue, Shape, WriteOptions,
    io::MemorySource,
};
use std::io::Cursor;

const INPUT: &[u8] = include_bytes!("fixtures/ttree_user_info/parameters.root");

fn open<T: AsRef<[u8]>>(bytes: T) -> RootFile<MemorySource<T>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(750_000).unwrap(),
    )
    .unwrap()
}

fn scalar(value: &LoadedObject) -> ScalarValue {
    let record = value.record();
    let payload = record.field_named(b"fVal").unwrap().unwrap();
    record.scalar(&payload).unwrap()
}

#[test]
fn reads_all_six_numeric_dictionaries_and_their_persisted_properties() {
    let file = open(INPUT);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"numeric").unwrap().unwrap())
        .unwrap();
    let info = tree.load_user_info().unwrap().unwrap();
    let expected = [
        (
            b"TParameter<bool>".as_slice(),
            b"dupe".as_slice(),
            3329780652,
            1 << 17,
            ScalarValue::Bool(true),
        ),
        (
            b"TParameter<float>",
            b"float",
            1396280242,
            1 << 18,
            ScalarValue::F32(-0.0),
        ),
        (
            b"TParameter<double>",
            b"double",
            1968899544,
            1 << 16,
            ScalarValue::F64(f64::from_bits(0x7ff8000000004b17)),
        ),
        (
            b"TParameter<int>",
            b"integer",
            4270151672,
            0,
            ScalarValue::I32(-101),
        ),
        (
            b"TParameter<long>",
            b"long\xfe",
            2441802020,
            1 << 19,
            ScalarValue::I64(-((1 << 45) + 9)),
        ),
        (
            b"TParameter<Long64_t>",
            b"int64",
            3647805264,
            1 << 20,
            ScalarValue::I64((1 << 54) + 19),
        ),
    ];
    for (index, (class, expected_name, checksum, mode, expected_value)) in
        expected.into_iter().enumerate()
    {
        let ObjectAvailability::Available(value) = info.entry(index).unwrap().object() else {
            panic!("expected admitted parameter at link {index}");
        };
        let source = value.source_class();
        assert_eq!(source.name(), class);
        assert_eq!(source.version(), 2);
        assert_eq!(source.checksum(), Some(checksum));
        let record = value.record();
        let name = record.field_named(b"fName").unwrap().unwrap();
        let field = record.field_named(b"fVal").unwrap().unwrap();
        assert_eq!(record.bytes(&name).unwrap(), expected_name);
        assert_eq!(field.shape(), Some(Shape::Primitive(expected_value.kind())));
        assert!(record.field_named(b"fTitle").unwrap().is_none());
        match (scalar(value), expected_value) {
            (ScalarValue::F32(actual), ScalarValue::F32(expected)) => {
                assert_eq!(actual.to_bits(), expected.to_bits())
            }
            (ScalarValue::F64(actual), ScalarValue::F64(expected)) => {
                assert_eq!(actual.to_bits(), expected.to_bits())
            }
            (actual, expected) => assert_eq!(actual, expected),
        }
        let base = record
            .record(&record.field_named(b"TObject").unwrap().unwrap())
            .unwrap();
        let id = base.field_named(b"fUniqueID").unwrap().unwrap();
        let bits = base.field_named(b"fBits").unwrap().unwrap();
        assert_eq!(base.u32(&id).unwrap(), 301 + index as u32);
        assert_eq!(base.u32(&bits).unwrap() & 0x00ff_ffff, mode | (1 << 21));
    }
    assert!(info.entry(0).unwrap().same_target(info.entry(8).unwrap()));

    let key = keys.key_latest(b"parameter-key").unwrap().unwrap();
    let plan = file
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let parameter = file.load_object(&plan).unwrap();
    assert_eq!(parameter.source_class().name(), b"TParameter<long>");
    assert_eq!(scalar(&parameter), ScalarValue::I64(-((1 << 45) + 9)));
    assert_eq!(scalar(&parameter).kind(), PrimitiveType::I64);
}

#[test]
fn named_lookup_preserves_link_order_and_checks_exhaustiveness() {
    let file = open(INPUT);
    let keys = file.key_catalog();
    let numeric = file
        .open_tree(&keys.key_latest(b"numeric").unwrap().unwrap())
        .unwrap();
    let mixed_key = keys.key_latest(b"mixed").unwrap().unwrap();
    let key_offset = mixed_key.offset();
    let mixed = file.open_tree(&mixed_key).unwrap();
    let numeric = numeric.load_user_info().unwrap().unwrap();
    let mixed = mixed.load_user_info().unwrap().unwrap();
    drop(keys);
    drop(file);

    let hits = numeric.find_all_named(b"dupe").unwrap().collect::<Vec<_>>();
    assert_eq!(
        hits.iter().map(|link| link.position()).collect::<Vec<_>>(),
        [0, 6, 8]
    );
    assert!(hits[0].same_target(hits[2]));
    assert!(!hits[0].same_target(hits[1]));
    assert_eq!(
        numeric.find_unique_named(b"dupe").err().unwrap().kind,
        ErrorKind::InvalidRequest
    );
    assert_eq!(
        numeric
            .find_unique_named(b"text")
            .unwrap()
            .unwrap()
            .position(),
        7
    );
    assert_eq!(
        numeric
            .find_unique_named(b"long\xfe")
            .unwrap()
            .unwrap()
            .position(),
        4
    );
    assert!(numeric.find_unique_named(b"absent").unwrap().is_none());

    let link = mixed.entry(1).unwrap();
    assert_eq!(link.name_bytes(), Some(b"integer".as_slice()));
    assert_eq!(mixed.entry(0).unwrap().name_bytes(), None);
    let ObjectAvailability::Unavailable(unknown) = mixed.entry(0).unwrap().object() else {
        panic!("missing unavailable link");
    };
    assert_eq!(unknown.class_name(), b"TObjArray");
    assert_eq!(unknown.class_version(), Some(3));
    assert_eq!(unknown.source_class().unwrap().checksum(), Some(0xa99e6552));
    assert_eq!(unknown.tree_key_offset(), key_offset);
    assert!(unknown.payload_offset() > 0);
    assert_eq!(unknown.reason(), "unsupported UserInfo object class");
    let error = mixed.find_unique_named(b"integer").err().unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.element_index(), Some(0));
    assert_eq!(error.read_context.unwrap().dataset_key_offset, key_offset);
    assert_eq!(
        mixed.find_all_named(b"absent").err().unwrap().kind,
        ErrorKind::Unsupported
    );
}

#[test]
fn an_unavailable_registered_shape_retains_its_catalog_evidence() {
    let file = open(INPUT);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"mixed").unwrap().unwrap())
        .unwrap();
    let info = tree
        .load_user_info_with_registry(&DecoderRegistry::empty())
        .unwrap()
        .unwrap();
    let ObjectAvailability::Unavailable(value) = info.entry(1).unwrap().object() else {
        panic!("empty registry unexpectedly decoded a parameter");
    };
    let source = value.source_class().unwrap();
    assert_eq!(source.name(), b"TParameter<int>");
    assert_eq!(source.version(), 2);
    assert_eq!(source.checksum(), Some(4270151672));
    assert!(
        source
            .members()
            .any(|member| member.name == b"fVal" && member.size == 4)
    );
    assert_eq!(info.entry(1).unwrap().name_bytes(), None);
}

#[test]
fn long_uses_its_source_schema_and_checks_the_eight_byte_wire_value() {
    // Raw offsets verified by the producer manifest. The four-byte source
    // declaration retains ROOT's eight-byte encoding for modern Long_t data.
    const SIZE: usize = 16924;
    const VALUES: [usize; 2] = [1464, 2825];
    let mut bytes = INPUT.to_vec();
    assert_eq!(&bytes[SIZE..SIZE + 4], &8u32.to_be_bytes());
    bytes[SIZE..SIZE + 4].copy_from_slice(&4u32.to_be_bytes());
    let file = open(&bytes);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"numeric").unwrap().unwrap())
        .unwrap();
    let error = tree.load_user_info().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Malformed);
    assert_eq!(
        error.context,
        "TParameter<long> value exceeds its declared width"
    );
    assert_eq!(error.element_index(), Some(4));
    assert!(error.object_context().is_some());
    assert!(error.read_context.is_some());
    for at in VALUES {
        assert_eq!(&bytes[at..at + 8], &(-((1i64 << 45) + 9)).to_be_bytes());
        bytes[at..at + 8].copy_from_slice(&(-12345i64).to_be_bytes());
    }
    let file = open(bytes);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"numeric").unwrap().unwrap())
        .unwrap();
    let info = tree.load_user_info().unwrap().unwrap();
    let ObjectAvailability::Available(value) = info.entry(4).unwrap().object() else {
        panic!("four-byte Long_t declaration disappeared");
    };
    assert_eq!(scalar(value), ScalarValue::I32(-12345));
    assert_eq!(value.source_class().members().last().unwrap().size, 4);
    let key = keys.key_latest(b"parameter-key").unwrap().unwrap();
    let plan = file
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let loaded = file.load_object(&plan).unwrap();
    assert_eq!(scalar(&loaded), ScalarValue::I32(-12345));
    assert_eq!(
        file.object::<froot::TParameter<i64>>("parameter-key")
            .unwrap()
            .value(),
        -12345
    );

    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(1_000_000, 4).unwrap(),
    )
    .unwrap();
    let encoder = EncoderRegistry::standard();
    writer
        .copy_object(
            &writer.root(),
            &key,
            &loaded,
            KeyCopyOptions::default(),
            &encoder,
        )
        .unwrap();
    let tree = writer
        .add_scalar_tree(&writer.root(), b"copied", b"x", PrimitiveType::I32)
        .unwrap();
    writer
        .copy_user_info_selected(&tree, &info, &[4], &encoder)
        .unwrap();
    let output = open(writer.finish().unwrap().destination.into_inner());
    let keys = output.key_catalog();
    let key = keys.key_latest(b"parameter-key").unwrap().unwrap();
    let plan = output
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    assert_eq!(
        scalar(&output.load_object(&plan).unwrap()),
        ScalarValue::I32(-12345)
    );
    let copied = output
        .open_tree(&keys.key_latest(b"copied").unwrap().unwrap())
        .unwrap();
    let metadata = copied.load_user_info().unwrap().unwrap();
    let ObjectAvailability::Available(value) = metadata.entry(0).unwrap().object() else {
        panic!("copied four-byte Long_t declaration disappeared");
    };
    assert_eq!(value.source_class().members().last().unwrap().size, 4);
    assert_eq!(scalar(value), ScalarValue::I32(-12345));
}
