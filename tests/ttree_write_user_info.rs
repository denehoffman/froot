use froot::{
    CountedBranch, CountedTreeWriter, CountedValues, DecoderRegistry, EncodeTarget,
    EncoderRegistry, ErrorKind, FileWriter, MultiFileWriter, ObjectAvailability, PrimitiveSlice,
    PrimitiveType, ReadOptions, RootFile, ScalarValue, UserInfoBuilder, UserInfoProperties,
    WriteCompression, WriteOptions, WriterState, io::MemorySource,
};
use std::io::Cursor;

fn open<T: AsRef<[u8]>>(bytes: T) -> RootFile<MemorySource<T>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap()
}

fn options() -> WriteOptions {
    WriteOptions::new(2_000_000, 2).unwrap()
}

fn oracle_output(name: &str, bytes: &[u8]) {
    if let Some(dir) = std::env::var_os("FROOT_USER_INFO_WRITE_OUTPUT") {
        std::fs::write(std::path::PathBuf::from(dir).join(name), bytes).unwrap();
    }
}

#[test]
fn attaching_after_an_append_freezes_ordered_links_and_rejects_a_bad_replacement() {
    let mut writer =
        FileWriter::new(Cursor::new(Vec::new()), b"events", b"value", options()).unwrap();
    writer.append(&[3, 5, 7]).unwrap();
    let mut info = UserInfoBuilder::new(b"accepted metadata");
    let shared = info.add_named(b"source", b"title\xff").unwrap();
    let equal = info.add_named(b"source", b"title\xff").unwrap();
    info.push(&shared, b"first").unwrap();
    info.push(&equal, b"equal").unwrap();
    info.push(&shared, b"alias").unwrap();
    writer.set_user_info(Some(&info)).unwrap();
    info.set_name(b"edited afterward");
    info.push(&shared, b"not\0representable").unwrap();
    assert_eq!(
        writer.set_user_info(Some(&info)).unwrap_err().kind,
        ErrorKind::InvalidRequest
    );
    let budget = writer.memory_budget();
    let limit = budget.snapshot().limit_bytes;
    let baseline = budget.snapshot().retained_bytes;
    let pressure = budget.reserve(limit - baseline).unwrap();
    let mut replacement = UserInfoBuilder::new(b"replacement");
    let target = replacement.add_string(b"cannot be admitted yet").unwrap();
    replacement.push(&target, b"").unwrap();
    assert_eq!(
        writer.set_user_info(Some(&replacement)).unwrap_err().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(writer.state(), WriterState::Open);
    drop(pressure);
    assert_eq!(budget.snapshot().retained_bytes, baseline);
    writer.append(&[11]).unwrap();
    let bytes = writer.finish().unwrap().destination.into_inner();
    let file = open(&bytes);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(tree.entries(), 4);
    let info = tree.load_user_info().unwrap().unwrap();
    assert_eq!(info.name_bytes(), b"accepted metadata");
    assert_eq!(info.len(), 3);
    let a = info.entry(0).unwrap();
    let b = info.entry(1).unwrap();
    let alias = info.entry(2).unwrap();
    assert!(a.same_target(alias));
    assert!(!a.same_target(b));
    assert_eq!(alias.option_bytes(), b"alias");
    let ObjectAvailability::Available(named) = b.object() else {
        panic!("missing TNamed")
    };
    let value = named.record();
    let title = value.field_named(b"fTitle").unwrap().unwrap();
    assert_eq!(value.bytes(&title).unwrap(), b"title\xff");
    oracle_output("single.root", &bytes);
}

#[test]
fn streamer_info_follows_the_last_accepted_snapshot_across_appends() {
    let mut info = UserInfoBuilder::new(b"metadata");
    let parameter = info
        .add_parameter(
            EncodeTarget::objectwise(b"TParameter<int>", 2),
            b"run",
            ScalarValue::I32(42),
        )
        .unwrap();
    info.push(&parameter, b"").unwrap();

    for compression in [
        WriteCompression::Raw,
        #[cfg(feature = "zlib")]
        WriteCompression::Zlib { level: 4 },
    ] {
        let write = |initial: bool, update: Option<bool>| {
            let mut writer = FileWriter::new(
                Cursor::new(Vec::new()),
                b"events",
                b"value",
                options().with_compression(compression),
            )
            .unwrap();
            if initial {
                writer.set_user_info(Some(&info)).unwrap();
            }
            writer.append(&[1, 2, 3]).unwrap();
            if let Some(keep) = update {
                writer.set_user_info(keep.then_some(&info)).unwrap();
            }
            writer.append(&[4, 5]).unwrap();
            writer.finish().unwrap().destination.into_inner()
        };
        for keep in [false, true] {
            let bytes = write(!keep, Some(keep));
            assert!(bytes == write(keep, None));
        }
    }
}

const PARAMETERS: &[(&[u8], &[u8], ScalarValue, u32)] = &[
    (
        b"TParameter<bool>",
        b"dupe",
        ScalarValue::Bool(true),
        1 << 17,
    ),
    (
        b"TParameter<float>",
        b"float",
        ScalarValue::F32(-0.0),
        1 << 18,
    ),
    (
        b"TParameter<double>",
        b"double",
        ScalarValue::F64(f64::from_bits(0x7ff8_0000_0000_4b17)),
        1 << 16,
    ),
    (b"TParameter<int>", b"integer", ScalarValue::I32(-101), 0),
    (
        b"TParameter<long>",
        b"long\xfe",
        ScalarValue::I64(-((1 << 45) + 9)),
        1 << 19,
    ),
    (
        b"TParameter<Long64_t>",
        b"int64",
        ScalarValue::I64((1 << 54) + 19),
        1 << 20,
    ),
];

#[test]
fn coordinated_trees_write_admitted_classes_options_and_absence() {
    let source = open(include_bytes!("fixtures/physics/physics.root").as_slice());
    let keys = source.key_catalog();
    let key = keys.key_latest(b"p4").unwrap().unwrap();
    let plan = source
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let record = source.load_object(&plan).unwrap();
    let mut extended = [b'o'; 260];
    extended[0] = b'L';
    extended[259] = 0xfe;
    let mut info = UserInfoBuilder::new(b"ordered info");
    info.set_properties(UserInfoProperties {
        unique_id: 712,
        status_bits: 1 << 17,
    });
    let mut first = None;
    for (position, &(class, name, value, status_bits)) in PARAMETERS.iter().enumerate() {
        let target = info
            .add_parameter(EncodeTarget::objectwise(class, 2), name, value)
            .unwrap();
        info.set_target_properties(
            &target,
            UserInfoProperties {
                unique_id: 301 + position as u32,
                status_bits: status_bits | (1 << 21),
            },
        )
        .unwrap();
        info.push(&target, b"parameter").unwrap();
        first.get_or_insert(target);
    }
    let named = info.add_named(b"dupe", b"title\xff").unwrap();
    let equal = info.add_named(b"dupe", b"title\xff").unwrap();
    let text = info.add_string(b"A\0\x80\xffZ").unwrap();
    info.push(&named, b"named").unwrap();
    info.push(&equal, &extended).unwrap();
    info.push(&text, b"text").unwrap();
    let vector = info
        .add_object(
            EncodeTarget::objectwise(b"TLorentzVector", 4),
            record.record(),
        )
        .unwrap();
    info.push(&vector, b"record").unwrap();
    let first = first.unwrap();
    info.push(&first, b"alias").unwrap();
    let empty = UserInfoBuilder::new(b"present empty");
    let mut scratch = UserInfoBuilder::new(b"");
    assert_eq!(
        scratch.push(&first, b"").unwrap_err().kind,
        ErrorKind::InvalidHandle
    );
    let wrong_type = scratch
        .add_parameter(
            EncodeTarget::objectwise(b"TParameter<float>", 2),
            b"wrong",
            ScalarValue::I64(0),
        )
        .unwrap();
    scratch.push(&wrong_type, b"").unwrap();

    for (compression, profile) in [
        (WriteCompression::Raw, "raw"),
        (WriteCompression::Zlib { level: 4 }, "zlib"),
    ] {
        if profile == "zlib" && !cfg!(feature = "zlib") {
            continue;
        }
        let mut writer = MultiFileWriter::new(
            Cursor::new(Vec::new()),
            options().with_compression(compression),
        )
        .unwrap();
        let root = writer.root();
        let [events, present, absent] = [b"events".as_slice(), b"empty", b"absent"].map(|name| {
            let dataset = writer
                .add_scalar_tree(&root, name, b"value", PrimitiveType::I32)
                .unwrap();
            writer
                .append_scalars(&dataset, PrimitiveSlice::I32(&[3, 5, 7]))
                .unwrap();
            dataset
        });
        writer.set_user_info(&events, Some(&info)).unwrap();
        assert_eq!(
            writer
                .set_user_info(&events, Some(&scratch))
                .unwrap_err()
                .kind,
            ErrorKind::InvalidRequest
        );
        assert_eq!(
            writer
                .set_user_info_with_registry(&events, Some(&info), &EncoderRegistry::empty())
                .unwrap_err()
                .kind,
            ErrorKind::Unsupported
        );
        writer.set_user_info(&present, Some(&info)).unwrap();
        writer.set_user_info(&present, Some(&empty)).unwrap();
        writer.set_user_info(&absent, Some(&info)).unwrap();
        writer.set_user_info(&absent, None).unwrap();
        writer
            .append_scalars(&events, PrimitiveSlice::I32(&[11]))
            .unwrap();
        let bytes = writer.finish().unwrap().destination.into_inner();
        let file = open(&bytes);
        let read = |name| {
            file.open_tree(&file.key_catalog().key_latest(name).unwrap().unwrap())
                .unwrap()
        };
        let events = read(b"events");
        assert_eq!(events.entries(), 4);
        let output = events.load_user_info().unwrap().unwrap();
        assert_eq!(output.unique_id(), 712);
        assert_eq!(output.status_bits(), 1 << 17);
        assert_eq!(output.len(), 11);
        for (position, &(class, name, expected, _)) in PARAMETERS.iter().enumerate() {
            let entry = output.entry(position).unwrap();
            assert_eq!(entry.name_bytes(), Some(name));
            assert_eq!(entry.option_bytes(), b"parameter");
            let ObjectAvailability::Available(value) = entry.object() else {
                panic!("missing parameter")
            };
            assert_eq!(value.source_class().name(), class);
            let value = value.record();
            let field = value.field_named(b"fVal").unwrap().unwrap();
            match (value.scalar(&field).unwrap(), expected) {
                (ScalarValue::F32(a), ScalarValue::F32(b)) => assert_eq!(a.to_bits(), b.to_bits()),
                (ScalarValue::F64(a), ScalarValue::F64(b)) => assert_eq!(a.to_bits(), b.to_bits()),
                (a, b) => assert_eq!(a, b),
            }
        }
        assert!(
            !output
                .entry(6)
                .unwrap()
                .same_target(output.entry(7).unwrap())
        );
        assert_eq!(output.entry(7).unwrap().option_bytes(), extended);
        assert_eq!(
            output.entry(8).unwrap().name_bytes(),
            Some(b"A\0\x80\xffZ".as_slice())
        );
        let ObjectAvailability::Available(vector) = output.entry(9).unwrap().object() else {
            panic!("missing qualified vector")
        };
        assert_eq!(vector.source_class().name(), b"TLorentzVector");
        assert!(
            output
                .entry(0)
                .unwrap()
                .same_target(output.entry(10).unwrap())
        );
        assert!(read(b"absent").load_user_info().unwrap().is_none());
        let empty = read(b"empty").load_user_info().unwrap().unwrap();
        assert!(empty.is_empty());
        assert_eq!(empty.name_bytes(), b"present empty");
        oracle_output(&format!("written-{profile}.root"), &bytes);
    }
}

#[test]
fn counted_tree_attaches_metadata_after_variable_baskets() {
    let rows = CountedValues {
        offsets: &[0, 1],
        inner_dimensions: &[],
        values: PrimitiveSlice::I32(&[12]),
    };
    let mut info = UserInfoBuilder::new(b"counted metadata");
    let target = info.add_string(b"attached").unwrap();
    info.push(&target, b"one").unwrap();
    info.push(&target, b"two").unwrap();
    for (compression, profile) in [
        (WriteCompression::Raw, "raw"),
        (WriteCompression::Zlib { level: 4 }, "zlib"),
    ] {
        if profile == "zlib" && !cfg!(feature = "zlib") {
            continue;
        }
        let mut writer = CountedTreeWriter::new(
            Cursor::new(Vec::new()),
            b"counted",
            b"n",
            &[CountedBranch {
                name: b"data",
                primitive: PrimitiveType::I32,
                inner_dimensions: &[],
                basket_entries: 1,
            }],
            options().with_compression(compression),
        )
        .unwrap();
        writer.append(&[1], &[rows]).unwrap();
        writer.set_user_info(Some(&info)).unwrap();
        for _ in 0..10 {
            writer.append(&[1], &[rows]).unwrap();
        }
        let bytes = writer.finish().unwrap().destination.into_inner();
        let file = open(&bytes);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"counted").unwrap().unwrap();
        let tree = file.open_tree(&key).unwrap();
        assert_eq!(tree.entries(), 11);
        let metadata = tree.load_user_info().unwrap().unwrap();
        assert!(
            metadata
                .entry(0)
                .unwrap()
                .same_target(metadata.entry(1).unwrap())
        );
        assert_eq!(metadata.entry(1).unwrap().option_bytes(), b"two");
        oracle_output(&format!("counted-{profile}.root"), &bytes);
    }
}
