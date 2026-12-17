#![cfg(any(unix, windows))]

use froot::{
    CancellationToken, DatasetHandle, Durability, ErrorKind, FieldValues, MultiFileWriter,
    PathWriteOptions, PathWriter, PrimitiveSlice, PrimitiveType, RNTupleFieldTarget, RNTupleInput,
    RNTupleWriteField, RNTupleWriteTarget, ReadOptions, ReplacePolicy, RootFile, WriteOptions,
    WriteStage, WriterInput,
};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Barrier,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "froot-path-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn options() -> WriteOptions {
    WriteOptions::new(1_000_000, 3).unwrap()
}

fn stage_values(writer: &mut PathWriter, values: &[i32]) -> DatasetHandle {
    let tree = writer
        .add_scalar_tree(&writer.root(), b"events", b"value.I", PrimitiveType::I32)
        .unwrap();
    writer
        .append_input(
            &tree,
            WriterInput::Scalars {
                branch: b"value.I",
                values: PrimitiveSlice::I32(values),
            },
        )
        .unwrap();
    tree
}

fn read_values(path: &Path) -> Vec<i32> {
    let file = RootFile::open(path, ReadOptions::with_budget(1_000_000).unwrap()).unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let tree = file.open_tree(&key).unwrap();
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..tree.entries(), 64, 256).unwrap();
    let mut values = Vec::new();
    while let Some(batch) = reader.try_next_batch().unwrap() {
        values.extend_from_slice(batch.column(&field).unwrap().as_i32().unwrap());
    }
    values
}

#[test]
fn typed_objects_preserve_payload_bytes_independently_of_the_key_name()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = TestDirectory::new();
    let path = directory.0.join("typed-objects.root");
    let mut output = froot::create(&path)?;
    let label = froot::TObjString::new(b"run\0alpha");
    use froot::{TNamed, TParameter};
    let named = froot::open("tests/fixtures/root_keys/directories.root")?
        .directory("nested")?
        .object::<TNamed>("same")?;
    let long = froot::open("tests/fixtures/ttree_user_info/parameters.root")?
        .object::<TParameter<i64>>("parameter-key")?;
    output.write_object("named_copy", &named)?;
    output.write_object("long_copy", &long)?;
    output.write_object("description", &TNamed::new("run", "first run"))?;
    output.write_object("flag", &TParameter::new("good", true))?;
    output.write_object("run_id", &TParameter::new("run", -17_i32))?;
    output.write_object("counter", &TParameter::new("events", (1_i64 << 54) + 3))?;
    output.write_object("weight", &TParameter::new("weight", -0.0_f32))?;
    output.write_object("scale", &TParameter::new("scale", 1.25_f64))?;
    output
        .create_directory("analysis")?
        .write_object("label", &label)?;
    output.write_object(b"literal/slash;7\xff", &label)?;
    assert!(
        output
            .directory("analysis")?
            .write_object("label", &label)
            .is_err()
    );
    output.finish()?;
    keep_skim_for_root(&path);

    let input = froot::open(&path)?;
    let analysis = input.directory("analysis")?;
    let named = input.object::<TNamed>("named_copy")?;
    assert_eq!(named.name(), b"payload-internal-name");
    assert_eq!(named.title(), b"nested value");
    assert_eq!(input.object::<TNamed>("description")?.title(), b"first run");
    let long = input.object::<TParameter<i64>>("long_copy")?;
    assert_eq!(long.name(), b"long\xfe");
    assert_eq!(long.value(), -((1_i64 << 45) + 9));
    assert!(input.object::<TParameter<bool>>("flag")?.value());
    assert_eq!(input.object::<TParameter<i32>>("run_id")?.value(), -17);
    assert_eq!(
        input.object::<TParameter<i64>>("counter")?.value(),
        (1_i64 << 54) + 3
    );
    assert_eq!(
        input.object::<TParameter<f32>>("weight")?.value().to_bits(),
        (-0.0_f32).to_bits()
    );
    assert_eq!(input.object::<TParameter<f64>>("scale")?.value(), 1.25);
    assert_eq!(
        input
            .object::<TParameter<f64>>("weight")
            .err()
            .unwrap()
            .kind,
        ErrorKind::Unsupported
    );
    let label = analysis.object::<froot::TObjString>("label")?;
    assert_eq!(label.as_bytes(), b"run\0alpha");
    assert_eq!(
        input
            .object::<froot::TObjString>(b"literal/slash;7\xff")?
            .as_bytes(),
        label.as_bytes()
    );
    assert_eq!(
        input
            .object::<froot::TObjString>("analysis")
            .err()
            .unwrap()
            .kind,
        ErrorKind::Unsupported
    );
    let key = analysis.key_exact(b"label", 1)?.unwrap();
    assert_eq!(
        analysis.object_at::<froot::TObjString>(&key)?.as_bytes(),
        b"run\0alpha"
    );

    let mut unsupported = fs::read(&path)?;
    let version = (key.offset() + u64::from(key.key_bytes())) as usize + 4;
    unsupported[version..version + 2].copy_from_slice(&2u16.to_be_bytes());
    let bad = RootFile::from_source(
        froot::io::MemorySource::new(unsupported),
        ReadOptions::default(),
    )?;
    assert_eq!(
        bad.directory("analysis")?
            .object::<froot::TObjString>("label")
            .err()
            .unwrap()
            .kind,
        ErrorKind::Unsupported
    );
    Ok(())
}

#[test]
fn typed_objects_choose_the_latest_cycle_and_allow_an_exact_key()
-> Result<(), Box<dyn std::error::Error>> {
    use froot::{DecoderRegistry, EncoderRegistry, KeyCopyOptions, KeyCycle, TObjString};
    let work = TestDirectory::new();
    let source = work.0.join("source.root");
    let output = work.0.join("cycles.root");
    let mut writer = froot::create(&source)?;
    writer.write_object("one", &TObjString::new("first"))?;
    writer.write_object("two", &TObjString::new("second"))?;
    writer.finish()?;
    let file = froot::open(&source)?;
    let root = file.root_directory();
    let registry = DecoderRegistry::standard();
    let mut writer = froot::create(&output)?;
    for (name, cycle) in [(b"two", 7), (b"one", 1)] {
        let key = root.key_latest(name)?.unwrap();
        let object = root.load_object(&root.prepare_object(&key, &registry)?)?;
        writer.copy_object(
            &writer.root(),
            &key,
            &object,
            KeyCopyOptions {
                name: Some(b"label"),
                cycle: Some(KeyCycle::Exact(cycle)),
                ..KeyCopyOptions::default()
            },
            &EncoderRegistry::standard(),
        )?;
    }
    writer.finish()?;
    let file = froot::open(&output)?;
    let keys = file.key_catalog();
    assert_eq!(file.object::<TObjString>("label")?.as_bytes(), b"second");
    assert_eq!(
        file.object_at::<TObjString>(&keys.key_exact(b"label", 1)?.unwrap())?
            .as_bytes(),
        b"first"
    );
    Ok(())
}

#[test]
fn everyday_directories_can_be_revisited_and_keep_dataset_names_scoped()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = TestDirectory::new();
    let path = directory.0.join("directory-skim.root");
    let tree_file = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/ttree_i32/events.root"
    ))
    .unwrap();
    let tree = tree_file.tree("events").unwrap();
    let ntuple_file = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/rntuple_discovery/mixed-raw.root"
    ))
    .unwrap();
    let ntuple = ntuple_file.rntuple("events").unwrap();
    let mut output = froot::create(&path).unwrap();
    output
        .create_directory("analysis")?
        .create_directory("runs")?;

    let mut skim = output
        .directory("analysis")?
        .directory("runs")?
        .create_tree("events", tree.schema())?;
    skim.append(&tree.rows()?.next().unwrap()?)?;
    let mut skim = output
        .directory("analysis")?
        .create_directory("hits")?
        .create_rntuple("events", ntuple.schema())?;
    skim.append(&ntuple.rows()?.next().unwrap()?)?;
    output
        .directory("analysis")?
        .create_directory("literal/slash;7")?;
    assert!(output.directory("missing").is_err());
    assert!(output.create_directory("analysis").is_err());
    assert!(
        output
            .directory("analysis")?
            .directory("runs")?
            .directory("events")
            .is_err()
    );
    output.finish()?;
    keep_skim_for_root(&path);

    let input = froot::open(&path)?;
    let analysis = input.directory("analysis")?;
    assert_eq!(analysis.directory("runs")?.tree("events")?.entries(), 1);
    assert_eq!(analysis.directory("hits")?.rntuple("events")?.entries(), 1);
    assert_eq!(analysis.directory(b"literal/slash;7")?.keys().count(), 0);
    assert!(analysis.directory("runs")?.directory("events").is_err());
    Ok(())
}

#[test]
fn schema_rntuple_skim_preserves_native_fields_and_append_order() {
    let directory = TestDirectory::new();
    let path = directory.0.join("rntuple-skim.root");
    let file = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/rntuple_discovery/mixed-raw.root"
    ))
    .unwrap();
    let source = file.rntuple("events").unwrap();
    let rows = source
        .rows()
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let mut output = froot::create(&path).unwrap();
    let mut skim = output.create_rntuple("events", source.schema()).unwrap();
    let incomplete = source
        .select(["event"])
        .unwrap()
        .rows()
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(
        skim.append(&incomplete).unwrap_err().kind,
        ErrorKind::InvalidRequest
    );
    skim.append(&rows[1]).unwrap();
    skim.append(&rows[0]).unwrap();
    output.finish().unwrap();
    keep_skim_for_root(&path);
    let file = froot::open(&path).unwrap();
    let ntuple = file.rntuple("events").unwrap();
    let rows = ntuple
        .rows()
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows[0].get::<i32>("event").unwrap(), 99);
    assert_eq!(rows[1].get::<i32>("event").unwrap(), 42);
    let hits = rows[1].schema().field_named(b"hits").unwrap().unwrap();
    assert_eq!(
        rows[1].view().primitive_sequence(&hits).unwrap().values(),
        PrimitiveSlice::I32(&[1, 2, 3])
    );
}

fn skim_rntuple_fixture(path: &Path, relative_input: &str, entries: &[u64]) {
    let input = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(relative_input);
    let input = froot::open(input).unwrap();
    let source = input.rntuple("events").unwrap();
    let mut output = froot::create(path).unwrap();
    let mut skim = output.create_rntuple("events", source.schema()).unwrap();
    for row in source.rows().unwrap() {
        let row = row.unwrap();
        if entries.contains(&row.entry()) {
            skim.append(&row).unwrap();
        }
    }
    output.finish().unwrap();
    keep_skim_for_root(path);
}

#[test]
fn schema_rntuple_skims_handle_nested_sequences_choices_and_empty_output() {
    let directory = TestDirectory::new();
    let nested_path = directory.0.join("nested-skim.root");
    skim_rntuple_fixture(
        &nested_path,
        "rntuple_composites/producer.root",
        &[2, 6, 12, 13],
    );
    let file = froot::open(&nested_path).unwrap();
    let ntuple = file.rntuple("events").unwrap();
    let rows = ntuple
        .rows()
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows.len(), 4);
    let record = rows[0].record("pair").unwrap();
    let first = record.field_named(b"_0").unwrap().unwrap();
    assert_eq!(record.i32(&first).unwrap(), -500);
    let nested = ntuple
        .select(["nested"])
        .unwrap()
        .batches()
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let sequences = nested
        .field_column("nested")
        .unwrap()
        .as_sequence()
        .unwrap();
    assert_eq!(sequences.row(0).unwrap().len(), 2);
    assert!(sequences.row(1).unwrap().is_empty());

    let choices_path = directory.0.join("choices-skim.root");
    skim_rntuple_fixture(
        &choices_path,
        "rntuple_choices/producer.root",
        &[1, 2, 6, 8, 13],
    );
    let file = froot::open(&choices_path).unwrap();
    let ntuple = file.rntuple("events").unwrap();
    let rows = ntuple
        .rows()
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows.len(), 5);
    let optional = rows[0].schema().field_named(b"maybe").unwrap().unwrap();
    let variant = rows[0].schema().field_named(b"choice").unwrap().unwrap();
    let froot::ChoiceValue::Present { index, column, .. } =
        rows[0].view().choice(&optional).unwrap()
    else {
        panic!("expected present optional");
    };
    assert_eq!(column.as_i32().unwrap()[index], -38);
    assert!(matches!(
        rows[2].view().choice(&optional).unwrap(),
        froot::ChoiceValue::Absent
    ));
    let froot::ChoiceValue::Present {
        alternative: 1,
        index,
        column,
    } = rows[0].view().choice(&variant).unwrap()
    else {
        panic!("expected real variant");
    };
    assert_eq!(column.as_f64().unwrap()[index].to_bits(), 1 << 63);

    let empty_path = directory.0.join("rntuple-empty.root");
    skim_rntuple_fixture(&empty_path, "rntuple_choices/producer.root", &[]);
    let file = froot::open(&empty_path).unwrap();
    let ntuple = file.rntuple("events").unwrap();
    assert_eq!(ntuple.schema().len(), 2);
    assert_eq!(ntuple.rows().unwrap().count(), 0);
}

#[test]
fn schema_rntuple_skim_preserves_native_string_bytes() {
    let directory = TestDirectory::new();
    let path = directory.0.join("strings-skim.root");
    skim_rntuple_fixture(&path, "rntuple_strings/producer.root", &[2, 3]);
    let file = froot::open(&path).unwrap();
    let ntuple = file.rntuple("events").unwrap();
    let rows = ntuple
        .rows()
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let value = rows[0].schema().field_named(b"value").unwrap().unwrap();
    assert_eq!(rows[0].view().bytes(&value).unwrap(), b"x\0y");
    assert_eq!(
        rows[1].view().bytes(&value).unwrap(),
        &[0xff, 0, 0x80, b'z']
    );
}

#[test]
fn rntuple_skim_preserves_an_untyped_record_with_positional_member_names() {
    use froot::{RNTupleWriteOptions, RNTupleWriter, io::MemorySource};
    let members = [b"_0", b"_1"].map(|name| {
        RNTupleWriteField::Native(RNTupleFieldTarget {
            name,
            primitive: PrimitiveType::I32,
            dimensions: &[],
        })
    });
    let fields = [RNTupleWriteField::Record {
        name: b"group",
        fields: &members,
    }];
    let mut writer = RNTupleWriter::new_fields(
        std::io::Cursor::new(Vec::new()),
        b"events",
        &fields,
        RNTupleWriteOptions::new(1_000_000, 2, 4).unwrap(),
    )
    .unwrap();
    let values = [1, 2].each_ref().map(|value| {
        RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::I32(
            std::slice::from_ref(value),
        )))
    });
    writer
        .append_columns(&[RNTupleInput::Record(&values)])
        .unwrap();
    let bytes = writer.finish().unwrap().destination.into_inner();
    let file = RootFile::from_source(MemorySource::new(bytes), ReadOptions::default()).unwrap();
    let source = file.rntuple("events").unwrap();
    let directory = TestDirectory::new();
    let path = directory.0.join("record-skim.root");
    let mut output = froot::create(&path).unwrap();
    let mut skim = output.create_rntuple("events", source.schema()).unwrap();
    skim.append(&source.rows().unwrap().next().unwrap().unwrap())
        .unwrap();
    output.finish().unwrap();
    let file = froot::open(&path).unwrap();
    let ntuple = file.rntuple("events").unwrap();
    assert_eq!(ntuple.fields().next().unwrap().type_name, "");
    let row = ntuple.rows().unwrap().next().unwrap().unwrap();
    let group = row.record("group").unwrap();
    assert_eq!(
        group
            .i32(&group.field_named(b"_1").unwrap().unwrap())
            .unwrap(),
        2
    );
}

#[test]
fn skims_match_columns_by_name_even_when_projections_change_order()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = TestDirectory::new();
    let input = dir.0.join("input.root");
    let mut writer = froot::create(&input)?;
    let fields = ["x", "y", "z"].map(|name| (name, PrimitiveType::I32));
    writer
        .create_scalar_tree("events", &fields)?
        .append_columns(&[
            PrimitiveSlice::I32(&[1, 2]),
            PrimitiveSlice::I32(&[10, 20]),
            PrimitiveSlice::I32(&[100, 200]),
        ])?;
    writer.finish()?;
    let file = froot::open(input)?;
    let source = file.tree("events")?;
    let selection = source.select(["x", "y"])?;
    let first = selection.rows()?.next().unwrap()?;
    let second = source.select(["y", "x"])?.rows()?.nth(1).unwrap()?;
    let wrong = source.select(["x", "z"])?.rows()?.next().unwrap()?;

    let path = dir.0.join("selected.root");
    let mut output = froot::create(&path)?;
    let mut tree = output.create_tree("tree", selection.schema())?;
    tree.append(&second)?;
    assert_eq!(
        tree.append(&wrong).unwrap_err().kind,
        ErrorKind::InvalidRequest
    );
    tree.append(&first)?;
    let mut ntuple = output.create_rntuple("ntuple", selection.schema())?;
    ntuple.append(&second)?;
    assert_eq!(
        ntuple.append(&wrong).unwrap_err().kind,
        ErrorKind::InvalidRequest
    );
    ntuple.append(&first)?;
    output.finish()?;

    let file = froot::open(path)?;
    let values = |row: Result<froot::ScanRow, froot::Error>| {
        let row = row.unwrap();
        (row.get::<i32>("x").unwrap(), row.get::<i32>("y").unwrap())
    };
    let expected = [(2, 20), (1, 10)];
    assert_eq!(
        file.tree("tree")?.rows()?.map(values).collect::<Vec<_>>(),
        expected
    );
    assert_eq!(
        file.rntuple("ntuple")?
            .rows()?
            .map(values)
            .collect::<Vec<_>>(),
        expected
    );
    Ok(())
}

#[test]
fn schema_tree_skim_keeps_only_accepted_rows_and_all_selected_branch_shapes() {
    let directory = TestDirectory::new();
    let path = directory.0.join("skim.root");
    let input = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/ttree_projection/events.root"
    ))
    .unwrap();
    let tree = input.tree("events").unwrap();
    let projection = tree.select(["x", "y"]).unwrap();
    let mut rows = projection.rows().unwrap();
    let first = rows.next().unwrap().unwrap();
    let accepted = rows.nth(512).unwrap().unwrap();
    let mut output = froot::create(&path).unwrap();
    let mut skim = output.create_tree("events", first.schema()).unwrap();
    skim.append(&accepted).unwrap();
    skim.append(&first).unwrap();
    output.finish().unwrap();
    keep_skim_for_root(&path);

    let reopened = froot::open(&path).unwrap();
    let tree = reopened.tree("events").unwrap();
    assert_eq!(tree.schema().len(), 2);
    let rows = tree.rows().unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].get::<i32>("x").unwrap(), 1529);
    assert_eq!(rows[0].get::<f64>("y").unwrap(), 513.25);
    assert_eq!(rows[1].get::<i32>("x").unwrap(), -10);
    assert_eq!(rows[1].get::<f64>("y").unwrap(), 0.25);
}

#[test]
fn schema_tree_skim_preserves_user_info_and_aliases_across_baskets() {
    use froot::{UserInfoBuilder, WriteCompression};

    let directory = TestDirectory::new();
    let input = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/ttree_projection/events.root"
    ))
    .unwrap();
    let source = input.tree("events").unwrap();
    let projection = source.select(["x", "y"]).unwrap();
    let payload = vec![b'x'; 96 * 1024];
    let mut metadata = UserInfoBuilder::new(b"skim selection");
    let text = metadata.add_string(&payload).unwrap();
    metadata.push(&text, b"first").unwrap();
    metadata.push(&text, b"alias").unwrap();
    let profiles = [
        ("skim-user-info.root", WriteCompression::Raw),
        #[cfg(feature = "zlib")]
        (
            "skim-user-info-zlib.root",
            WriteCompression::Zlib { level: 4 },
        ),
    ];
    let mut prior = None;
    for (name, compression) in profiles {
        let path = directory.0.join(name);
        let options = WriteOptions::new(3_000_000, 3)
            .unwrap()
            .with_compression(compression);
        let mut output = PathWriter::create(&path, options).unwrap();
        let mut skim = output.create_tree("events", projection.schema()).unwrap();
        let mut rows = projection.rows().unwrap();
        skim.append(&rows.next().unwrap().unwrap()).unwrap();
        if let Some(info) = &prior {
            skim.copy_user_info(info).unwrap();
        } else {
            skim.set_user_info(Some(&metadata)).unwrap();
        }
        for row in rows.take(6) {
            skim.append(&row.unwrap()).unwrap();
        }
        output.finish().unwrap();
        keep_skim_for_root(&path);

        let reopened = froot::open(&path).unwrap();
        let tree = reopened.tree("events").unwrap();
        assert_eq!(tree.entries(), 7);
        assert_eq!(tree.rows().unwrap().count(), 7);
        let info = tree.load_user_info().unwrap().unwrap();
        assert_eq!(info.name_bytes(), b"skim selection");
        assert_eq!(info.len(), 2);
        let first = info.entry(0).unwrap();
        let alias = info.entry(1).unwrap();
        assert!(first.same_target(alias));
        assert_eq!(first.name_bytes(), Some(payload.as_slice()));
        assert_eq!(first.option_bytes(), b"first");
        assert_eq!(alias.option_bytes(), b"alias");
        prior = Some(info);
    }
}

#[test]
fn skim_copies_string_collections_with_fresh_shared_references() {
    let directory = TestDirectory::new();
    let file = froot::open("tests/fixtures/ttree_user_info/string-map.root").unwrap();
    let tree = file.tree("events").unwrap();
    let info = tree.load_user_info().unwrap().unwrap();
    let row = tree.rows().unwrap().next().unwrap().unwrap();
    let path = directory.0.join("collections.root");
    let mut output = PathWriter::create(&path, options()).unwrap();
    for (name, selection) in [("forward", [0, 2]), ("reverse", [2, 0])] {
        let mut skim = output.create_tree(name, tree.schema()).unwrap();
        skim.copy_user_info_selected(&info, &selection).unwrap();
        // The remaining mixed-class map cannot replace a valid snapshot.
        assert_eq!(
            skim.copy_user_info(&info).unwrap_err().kind,
            ErrorKind::Unsupported
        );
        for _ in 0..35 {
            skim.append(&row).unwrap();
        }
    }
    output.finish().unwrap();
    keep_skim_for_root(&path);

    let file = froot::open(&path).unwrap();
    for (name, map_at) in [("forward", 0), ("reverse", 1)] {
        let tree = file.tree(name).unwrap();
        assert_eq!(tree.entries(), 35);
        let copy = tree.load_user_info().unwrap().unwrap();
        assert_eq!(copy.len(), 2);
        let map = copy.entry(map_at).unwrap().string_map().unwrap();
        let list = copy.entry(1 - map_at).unwrap().string_list().unwrap();
        assert_eq!(map.name_bytes(), b"PositionToPIDMap");
        assert_eq!(list.name_bytes(), b"ParticleNameList");
        assert!(
            map.pairs()
                .eq(info.entry(0).unwrap().string_map().unwrap().pairs())
        );
        assert!(
            list.entries()
                .eq(info.entry(2).unwrap().string_list().unwrap().entries())
        );
        let shared = list.entries().next().unwrap().value.unwrap();
        assert!(
            map.pairs()
                .filter_map(|p| p.value)
                .all(|s| std::ptr::eq(s, shared))
        );
        assert!(
            list.entries()
                .all(|s| std::ptr::eq(s.value.unwrap(), shared))
        );
        let next = directory.0.join(format!("recopy-{name}.root"));
        let mut output = PathWriter::create(&next, options()).unwrap();
        output
            .create_tree("events", tree.schema())
            .unwrap()
            .copy_user_info(&copy)
            .unwrap();
        output.finish().unwrap();
        let reopened = froot::open(next).unwrap();
        assert_eq!(
            reopened
                .tree("events")
                .unwrap()
                .load_user_info()
                .unwrap()
                .unwrap()
                .len(),
            2
        );
    }
}

#[test]
fn heterogeneous_user_info_keeps_nested_aliases_and_options() {
    fn check(info: &froot::UserInfo) {
        let entry = info.entry(0).unwrap();
        assert!(entry.string_map().is_none());
        assert!(entry.string_list_map().is_none());
        let map = entry.collection().unwrap();
        assert_eq!(map.name_bytes(), b"mixed");
        let get = |name: &[u8]| {
            map.pairs()
                .unwrap()
                .find(|(key, _)| key.unwrap().string_bytes() == Some(name))
                .unwrap()
                .1
                .unwrap()
        };
        let name = get(b"name");
        let inner = get(b"nested");
        assert_eq!(name.string_bytes(), Some(&b"pion"[..]));
        assert!(
            inner
                .pairs()
                .unwrap()
                .next()
                .unwrap()
                .1
                .unwrap()
                .same_target(name)
        );
        let mut entries = get(b"children").entries().unwrap();
        let (first, option) = entries.next().unwrap();
        assert!(first.unwrap().same_target(name));
        assert_eq!(option, b"first");
        let (second, option) = entries.next().unwrap();
        assert!(second.unwrap().same_target(inner));
        assert_eq!(option, b"second");
        assert!(entries.next().is_none());
    }

    let directory = TestDirectory::new();
    let path = directory.0.join("mixed-info.root");
    let file = froot::open("tests/fixtures/ttree_user_info/mixed.root").unwrap();
    let tree = file.tree("events").unwrap();
    let info = tree.load_user_info().unwrap().unwrap();
    check(&info);
    let mut output = PathWriter::create(&path, options()).unwrap();
    let mut skim = output.create_tree("events", tree.schema()).unwrap();
    skim.copy_user_info(&info).unwrap();
    skim.append(&tree.rows().unwrap().next().unwrap().unwrap())
        .unwrap();
    output.finish().unwrap();
    keep_skim_for_root(&path);
    let file = froot::open(&path).unwrap();
    check(
        &file
            .tree("events")
            .unwrap()
            .load_user_info()
            .unwrap()
            .unwrap(),
    );
}

#[test]
fn full_skim_copies_decay_products_and_distinguishes_equal_strings() {
    let directory = TestDirectory::new();
    let path = directory.0.join("decay-skim.root");
    let input = froot::open("tests/fixtures/ttree_user_info/decay-map.root").unwrap();
    let source = input.tree("events").unwrap();
    let info = source.load_user_info().unwrap().unwrap();
    let mut output = PathWriter::create(&path, options()).unwrap();
    let mut skim = output.create_tree("events", source.schema()).unwrap();
    skim.copy_user_info(&info).unwrap();
    skim.append(&source.rows().unwrap().next().unwrap().unwrap())
        .unwrap();
    output.finish().unwrap();
    keep_skim_for_root(&path);

    let output = froot::open(&path).unwrap();
    let copy = output
        .tree("events")
        .unwrap()
        .load_user_info()
        .unwrap()
        .unwrap();
    let selected_path = directory.0.join("nested-aliases.root");
    let mut selected = PathWriter::create(&selected_path, options()).unwrap();
    selected
        .create_tree("events", source.schema())
        .unwrap()
        .copy_user_info_selected(&copy, &[0, 2, 2, 1])
        .unwrap();
    selected.finish().unwrap();
    let file = froot::open(&selected_path).unwrap();
    let aliases = file
        .tree("events")
        .unwrap()
        .load_user_info()
        .unwrap()
        .unwrap();
    assert!(
        aliases
            .entry(1)
            .unwrap()
            .same_target(aliases.entry(2).unwrap())
    );
    for info in [&info, &copy] {
        let entry = info.entry(0).unwrap();
        assert!(entry.string_map().is_none());
        let outer = info.entry(2).unwrap();
        assert_eq!(outer.name_bytes(), Some(b"pion".as_slice()));
        assert_eq!(outer.option_bytes(), b"outer");
        let map = entry.string_list_map().unwrap();
        assert_eq!(map.name_bytes(), b"DecayProductMap");
        let shared = info
            .entry(1)
            .unwrap()
            .string_list()
            .unwrap()
            .entries()
            .next()
            .unwrap()
            .value
            .unwrap();
        assert_eq!(map.pairs().len(), 2);
        for pair in map.pairs() {
            assert!(matches!(pair.key.unwrap(), b"parent" | b"other"));
            let list = pair.value.unwrap();
            assert_eq!(list.name_bytes(), b"daughters");
            let mut entries = list.entries();
            let first = entries.next().unwrap();
            let second = entries.next().unwrap();
            assert_eq!(first.option, b"leading");
            assert_eq!(second.option, b"second");
            assert_eq!(first.value, second.value);
            assert!(std::ptr::eq(shared, first.value.unwrap()));
            assert!(!std::ptr::eq(shared, second.value.unwrap()));
        }
    }
}

#[cfg(feature = "zlib")]
#[test]
fn skim_historical_mixed_trees_with_user_info_and_histograms()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = TestDirectory::new();
    for version in [534, 608, 612, 624] {
        let mixed = version != 624;
        let source = froot::open(format!("tests/fixtures/ttree_legacy/native{version}.root"))?;
        let tree = source.tree("events")?;
        let histogram = source.object::<froot::TH1D>("polarization")?;
        let path = directory.0.join(format!("historical-{version}.root"));
        let mut output = PathWriter::create(&path, options())?;
        let mut skim = output.create_tree("events", tree.schema())?;
        if mixed {
            skim.copy_user_info(&tree.load_user_info()?.unwrap())?;
        }
        for row in tree.rows()?.step_by(2) {
            skim.append(&row?)?;
        }
        output.write_object("polarization", &histogram)?;
        output.finish()?;
        keep_skim_for_root(&path);

        let file = froot::open(&path)?;
        let tree = file.tree("events")?;
        if mixed {
            let info = tree.load_user_info()?.unwrap();
            assert_eq!(
                info.entry(0).unwrap().name_bytes(),
                Some(b"NameToPIDMap".as_slice())
            );
        }
        assert_eq!(tree.entries(), 4);
        for row in tree.rows()? {
            let row = row?;
            assert_eq!(row.get::<u64>("EventNumber")?, (1 << 63) + 2 * row.entry());
            assert_eq!(row.get::<f64>("Weight")?, (2 * row.entry()) as f64 - 2.5);
            if !mixed {
                continue;
            }
            let vertex = row.record("Vertex")?;
            assert_eq!(
                vertex.f64(&vertex.field_named(b"fX")?.unwrap())?.to_bits(),
                (-0.0_f64).to_bits()
            );
        }
        let copy = file.object::<froot::TH1D>("polarization")?;
        assert_eq!(copy.edges(), histogram.edges());
        assert_eq!(copy.with_flow_bins(), histogram.with_flow_bins());
        assert_eq!(copy.sumw2(), histogram.sumw2());
        assert_eq!(copy.x_title(), b"energy");
        assert_eq!(copy.entries(), 5.);

        // A v1 outer frame requires its own dictionary and v7 TH1 base.
        let keys = file.key_catalog();
        let key = keys.key_latest(b"polarization")?.unwrap();
        let offset = (key.offset() + u64::from(key.key_bytes())) as usize;
        for (at, version) in [(offset + 4, 1_u16), (offset + 10, 7)] {
            let mut bytes = fs::read(&path)?;
            bytes[at..at + 2].copy_from_slice(&version.to_be_bytes());
            let bad =
                RootFile::from_source(froot::io::MemorySource::new(bytes), ReadOptions::default())?;
            assert_eq!(
                bad.object::<froot::TH1D>("polarization")
                    .err()
                    .unwrap()
                    .kind,
                ErrorKind::Unsupported
            );
        }
    }
    Ok(())
}

fn keep_skim_for_root(path: &Path) {
    if let Some(directory) = std::env::var_os("FROOT_SKIM_OUTPUT") {
        fs::copy(
            path,
            PathBuf::from(directory).join(path.file_name().unwrap()),
        )
        .unwrap();
    }
}

#[test]
fn scalar_columns_create_independent_branches_and_validate_whole_batches() {
    use PrimitiveSlice::{F32, F64, U64};
    let directory = TestDirectory::new();
    let path = directory.0.join("scalar-columns.root");
    let mut output = PathWriter::create(&path, options()).unwrap();
    let branches = [
        ("event_id", PrimitiveType::U64),
        ("energy", PrimitiveType::F32),
        ("weight", PrimitiveType::F64),
    ];
    output.create_scalar_tree("empty", &branches).unwrap();
    assert!(
        output
            .create_scalar_tree("duplicate", &[branches[0]; 2])
            .is_err()
    );
    let mut tree = output
        .create_directory("analysis")
        .unwrap()
        .create_scalar_tree("events", &branches)
        .unwrap();
    let id = 1_u64 << 63;
    assert_eq!(
        tree.append_columns(&[U64(&[id]), F32(&[1.0]), F64(&[])])
            .unwrap_err()
            .field_name(),
        Some(b"weight".as_slice())
    );
    assert_eq!(
        tree.append_columns(&[U64(&[id]), F64(&[1.0]), F64(&[-1.0])])
            .unwrap_err()
            .field_name(),
        Some(b"energy".as_slice())
    );
    tree.append_columns(&[U64(&[id, id + 1]), F32(&[1.0, 2.0]), F64(&[-1.0, 2.0])])
        .unwrap();
    tree.append_columns(&[
        U64(&[id + 2, id + 3, id + 4, id + 5]),
        F32(&[3.0, 4.0, 5.0, 6.0]),
        F64(&[-3.0, 4.0, -5.0, 6.0]),
    ])
    .unwrap();
    output.finish().unwrap();
    keep_skim_for_root(&path);

    let reopened = froot::open(&path).unwrap();
    let empty = reopened.tree("empty").unwrap();
    assert_eq!(empty.entries(), 0);
    assert_eq!(empty.schema().len(), 3);
    let analysis = reopened.directory("analysis").unwrap();
    let events = analysis.tree("events").unwrap();
    assert_eq!(
        events
            .schema()
            .fields()
            .map(|field| field.name().to_owned())
            .collect::<Vec<_>>(),
        [b"event_id".as_slice(), b"energy", b"weight"]
    );
    let rows = events
        .rows()
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows.len(), 6);
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.get::<u64>("event_id").unwrap(), id + index as u64);
        assert_eq!(row.get::<f32>("energy").unwrap(), (index + 1) as f32);
        let weight = (index + 1) as f64;
        assert_eq!(
            row.get::<f64>("weight").unwrap(),
            if index % 2 == 0 { -weight } else { weight }
        );
    }
}

#[test]
fn declares_and_writes_amptools_columns_from_scratch() {
    use PrimitiveSlice::{F32, I32};
    use froot::{CountedValues, TreeBranchTarget, TreeBranchValues};
    let directory = TestDirectory::new();
    let path = directory.0.join("amptools-columns.root");
    let mut output = PathWriter::create(&path, options()).unwrap();
    let float = TreeBranchTarget::Scalar(PrimitiveType::F32);
    let particles = TreeBranchTarget::Counted {
        primitive: PrimitiveType::F32,
        counter: 0,
        inner_dimensions: &[],
    };
    let mut kin = output
        .create_tree_from_branches(
            "kin",
            &[
                (
                    "NumFinalState",
                    TreeBranchTarget::Scalar(PrimitiveType::I32),
                ),
                ("E_Beam", float),
                ("Px_Beam", float),
                ("Py_Beam", float),
                ("Pz_Beam", float),
                ("Weight", float),
                ("E_FinalState", particles),
                ("Px_FinalState", particles),
                ("Py_FinalState", particles),
                ("Pz_FinalState", particles),
            ],
        )
        .unwrap();
    let counted = |offsets, values| {
        TreeBranchValues::Counted(CountedValues {
            offsets,
            inner_dimensions: &[],
            values: F32(values),
        })
    };
    let powers = [3.0, 4.0, 5.0, 6.0];
    let momenta = [1.0, -1.0, 2.0, -2.0];
    let zero = F32(&[0.0, 0.0]).into();
    let input = |offsets| {
        [
            I32(&[2, 2]).into(),
            F32(&[8.0, 9.0]).into(),
            zero,
            zero,
            F32(&[8.0, 9.0]).into(),
            F32(&[-0.5, 1.25]).into(),
            counted(offsets, &powers),
            counted(&[0, 2, 4], &momenta),
            counted(&[0, 2, 4], &momenta),
            counted(&[0, 2, 4], &momenta),
        ]
    };
    assert_eq!(
        kin.append_branch_columns(&input(&[0, 1, 4]))
            .unwrap_err()
            .field_name(),
        Some(b"E_FinalState".as_slice())
    );
    for _ in 0..2 {
        kin.append_branch_columns(&input(&[0, 2, 4])).unwrap();
    }
    output.finish().unwrap();
    keep_skim_for_root(&path);
    let file = froot::open(&path).unwrap();
    let tree = file.tree("kin").unwrap();
    let rows = tree.rows().unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(rows.len(), 4);
    let field = rows[0]
        .schema()
        .field_named(b"E_FinalState")
        .unwrap()
        .unwrap();
    for (index, row) in rows.iter().enumerate() {
        let index = index % 2;
        assert_eq!(row.get::<i32>("NumFinalState").unwrap(), 2);
        assert_eq!(row.get::<f32>("Weight").unwrap(), [-0.5, 1.25][index]);
        assert_eq!(
            row.view().primitive_sequence(&field).unwrap().values(),
            F32(&powers[2 * index..2 * index + 2])
        );
    }
}

#[test]
fn schema_tree_skims_preserve_counted_arrays_and_reject_incomplete_rows() {
    let directory = TestDirectory::new();
    let path = directory.0.join("counted-skim.root");
    let empty = directory.0.join("counted-empty.root");
    let input = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/ttree_counted/events.root"
    ))
    .unwrap();
    let source = input.tree("events").unwrap();
    let incomplete = source
        .select(["n"])
        .unwrap()
        .rows()
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let mut output = PathWriter::create(&path, options()).unwrap();
    let mut skim = output.create_tree("events", source.schema()).unwrap();
    assert_eq!(
        skim.append(&incomplete).unwrap_err().kind,
        ErrorKind::InvalidRequest
    );
    for row in source.rows().unwrap() {
        let row = row.unwrap();
        if [0, 2, 5, 8].contains(&row.entry()) {
            skim.append(&row).unwrap();
        }
    }
    output.finish().unwrap();
    keep_skim_for_root(&path);
    let reopened = froot::open(&path).unwrap();
    let tree = reopened.tree("events").unwrap();
    let rows = tree.rows().unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(rows.len(), 4);
    let pairs = rows[0].schema().field_named(b"pairs").unwrap().unwrap();
    for (row, expected) in rows.iter().zip([0, 6, 7, 0]) {
        assert_eq!(row.get::<i32>("n").unwrap(), expected);
        assert_eq!(
            row.view().primitive_sequence(&pairs).unwrap().len(),
            expected as usize
        );
    }
    assert_eq!(
        rows[1]
            .view()
            .primitive_sequence(&pairs)
            .unwrap()
            .values()
            .get(3),
        Some(froot::ScalarValue::F32(-2.25))
    );
    let mut output = froot::create(&empty).unwrap();
    output.create_tree("events", source.schema()).unwrap();
    output.finish().unwrap();
    keep_skim_for_root(&empty);
    let reopened = froot::open(&empty).unwrap();
    assert_eq!(reopened.tree("events").unwrap().rows().unwrap().count(), 0);

    let mut collision = froot::create(&path).unwrap();
    collision.create_tree("events", source.schema()).unwrap();
    assert!(collision.finish().is_err());
    assert_eq!(
        froot::open(&path)
            .unwrap()
            .tree("events")
            .unwrap()
            .entries(),
        4
    );
}

#[test]
fn schema_tree_skim_preserves_unsigned_counters() {
    let directory = TestDirectory::new();
    let path = directory.0.join("unsigned-skim.root");
    let source = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/ttree_counted/unsigned.root"
    ))
    .unwrap();
    let source = source.tree("events").unwrap();
    let source = source.select(["NumBeam", "Beam__PID"]).unwrap();
    let mut output = PathWriter::create(&path, options()).unwrap();
    let mut skim = output.create_tree("events", source.schema()).unwrap();
    for row in source.rows().unwrap() {
        let row = row.unwrap();
        if [0, 2, 3].contains(&row.entry()) {
            skim.append(&row).unwrap();
        }
    }
    output.finish().unwrap();
    keep_skim_for_root(&path);
    let output = froot::open(&path).unwrap();
    let tree = output.tree("events").unwrap();
    let rows = tree.rows().unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(rows.len(), 3);
    for (row, expected) in rows.iter().zip([&[][..], &[20, 21], &[30, 31, 32]]) {
        let pid = row.schema().field_named(b"Beam__PID").unwrap().unwrap();
        assert_eq!(row.get::<u32>("NumBeam").unwrap(), expected.len() as u32);
        assert_eq!(
            row.view().primitive_sequence(&pid).unwrap().values(),
            PrimitiveSlice::I32(expected)
        );
    }
}

#[path = "fixtures/conventional_records/declarations.rs"]
mod declarations;

#[test]
fn registered_object_skims_preserve_nested_streamers_and_require_a_matching_encoder() {
    let directory = TestDirectory::new();
    let path = directory.0.join("registered-skim.root");
    let source = froot::open("tests/fixtures/conventional_records/records.root").unwrap();
    let tree = source.tree("events").unwrap();
    let selection = tree.select(["record"]).unwrap();
    let mut output = PathWriter::create(&path, options()).unwrap();
    assert_eq!(
        output
            .create_tree("events", selection.schema())
            .err()
            .unwrap()
            .kind,
        ErrorKind::Unsupported
    );
    static OTHER: froot::ClassDeclaration = froot::ClassDeclaration::new(
        b"RunEvent",
        2,
        1,
        &[froot::MemberDeclaration::scalar(
            b"id",
            b"",
            PrimitiveType::I32,
        )],
    );
    let mut ambiguous = declarations::encoders().unwrap();
    ambiguous
        .register_conventional(&OTHER, &[], froot::RegistrationPolicy::RejectConflict)
        .unwrap();
    assert_eq!(
        output
            .create_tree_with_registry("events", selection.schema(), &ambiguous)
            .err()
            .unwrap()
            .kind,
        ErrorKind::InvalidRequest
    );
    let mut skim = output
        .create_tree_with_registry(
            "events",
            selection.schema(),
            &declarations::encoders().unwrap(),
        )
        .unwrap();
    for row in selection.rows().unwrap().take(7) {
        skim.append(&row.unwrap()).unwrap();
    }
    output.finish().unwrap();
    let output = froot::open(&path).unwrap();
    let tree = output.tree("events").unwrap();
    assert_eq!(tree.entries(), 7);
    for row in tree.rows().unwrap() {
        let row = row.unwrap();
        let record = row.record("record").unwrap();
        let point = record
            .record(&record.field_named(b"point").unwrap().unwrap())
            .unwrap();
        assert_eq!(
            point
                .u32(&point.field_named(b"channel").unwrap().unwrap())
                .unwrap(),
            0x8000_0000 + row.entry() as u32
        );
    }
}

#[test]
fn mixed_object_skim_preserves_full_and_projected_rows() {
    let directory = TestDirectory::new();
    let path = directory.0.join("mixed-skim.root");
    let input = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/ttree_projection/events.root"
    ))
    .unwrap();
    let source = input.tree("events").unwrap();
    let mut output = PathWriter::create(&path, options()).unwrap();
    let mut skim = output.create_tree("events", source.schema()).unwrap();
    for row in source.rows().unwrap().take(8).step_by(2) {
        skim.append(&row.unwrap()).unwrap();
    }
    let selection = source.select(["p4", "y"]).unwrap();
    let mut skim = output.create_tree("selected", selection.schema()).unwrap();
    for row in selection.rows().unwrap().take(8).step_by(2) {
        skim.append(&row.unwrap()).unwrap();
    }
    output.finish().unwrap();
    keep_skim_for_root(&path);
    let output = froot::open(&path).unwrap();
    for name in ["events", "selected"] {
        let tree = output.tree(name).unwrap();
        assert_eq!(tree.entries(), 4);
        for row in tree.rows().unwrap() {
            let row = row.unwrap();
            let index = 2 * row.entry() as i32;
            if name == "events" {
                assert_eq!(row.get::<i32>("x").unwrap(), 3 * index - 10);
            }
            assert_eq!(row.get::<f64>("y").unwrap(), f64::from(index) + 0.25);
            let p4 = row.record("p4").unwrap();
            assert_eq!(
                p4.f64(&p4.field_named(b"fE").unwrap().unwrap()).unwrap(),
                f64::from(index) + 10.
            );
        }
    }
}

#[test]
fn mixed_skim_preserves_clone_slots_and_converts_memberwise_transport() {
    let directory = TestDirectory::new();
    for (name, source, lengths) in [
        (
            "sparse",
            "clones_sparse/sparse",
            [0, 3, 4, 8, 4, 5, 2, 6, 0],
        ),
        (
            "memberwise",
            "clones_memberwise/events",
            [0, 3, 1, 5, 0, 2, 4, 1, 0],
        ),
    ] {
        let path = directory.0.join(format!("{name}-skim.root"));
        let file = froot::open(format!("tests/fixtures/{source}.root")).unwrap();
        let tree = file.tree("events").unwrap();
        let mut output = PathWriter::create(&path, options()).unwrap();
        let mut skim = output.create_tree("events", tree.schema()).unwrap();
        for row in tree.rows().unwrap() {
            skim.append(&row.unwrap()).unwrap();
        }
        output.create_tree("empty", tree.schema()).unwrap();
        output.finish().unwrap();
        keep_skim_for_root(&path);
        let output = froot::open(&path).unwrap();
        let empty = output.tree("empty").unwrap();
        assert_eq!(empty.entries(), 0);
        assert_eq!(empty.branches().len(), 2);
        assert_eq!(empty.rows().unwrap().count(), 0);
        let tree = output.tree("events").unwrap();
        assert_eq!(tree.entries(), 9);
        for row in tree.rows().unwrap() {
            let row = row.unwrap();
            let i = row.entry() as usize;
            for (branch, class) in [("p4s", "TLorentzVector"), ("v3s", "TVector3")] {
                let clones = row.record(branch).unwrap();
                let field = |name| clones.field_named(name).unwrap().unwrap();
                assert_eq!(clones.i32(&field(b"lower_bound")).unwrap(), -3);
                let slots = clones.sequence(&field(b"elements")).unwrap();
                assert_eq!(slots.source_class().unwrap().name(), class.as_bytes());
                assert_eq!(slots.len(), lengths[i]);
                for j in 0..slots.len() {
                    let present =
                        name == "memberwise" || [0, 7, 5, 5, 10, 0, 3, 1, 0][i] & (1 << j) != 0;
                    assert_eq!(slots.optional_row(j).unwrap().is_some(), present);
                }
            }
        }
    }
}

#[test]
fn mixed_declared_columns_reject_changing_clone_classes_before_append() {
    use froot::{TreeBranchTarget as Target, TreeBranchValues as Values, TreeObject};
    let directory = TestDirectory::new();
    let path = directory.0.join("declared-objects.root");
    let file = froot::open("tests/fixtures/clones_sparse/sparse.root").unwrap();
    let tree = file.tree("events").unwrap();
    let batch = |name| {
        let plan = tree
            .prepare(&tree.schema().field_named(name).unwrap().unwrap())
            .unwrap();
        let batch = plan
            .reader(0..4, 4, 50_000)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap();
        (batch, plan.field().clone())
    };
    let (p4, fp) = batch(b"p4s");
    let (v3, fv) = batch(b"v3s");
    let mut output = PathWriter::create(&path, options()).unwrap();
    let mut skim = output
        .create_tree_from_branches(
            "events",
            &[
                ("id", Target::Scalar(PrimitiveType::U64)),
                ("tracks", Target::Object(TreeObject::ClonesArray)),
            ],
        )
        .unwrap();
    let ids = Values::Scalar(PrimitiveSlice::U64(&[u64::MAX, 2, 3, 4]));
    let tracks = Values::Object(p4.column(&fp).unwrap().as_record().unwrap());
    let wrong = Values::Object(v3.column(&fv).unwrap().as_record().unwrap());
    skim.append_branch_columns(&[ids, tracks]).unwrap();
    assert_eq!(
        skim.append_branch_columns(&[ids, wrong]).unwrap_err().kind,
        ErrorKind::InvalidRequest
    );
    skim.append_branch_columns(&[ids, tracks]).unwrap();
    output.finish().unwrap();
    keep_skim_for_root(&path);
    let file = froot::open(&path).unwrap();
    let tree = file.tree("events").unwrap();
    assert_eq!(tree.entries(), 8);
    let row = tree.rows().unwrap().next().unwrap().unwrap();
    assert_eq!(row.get::<u64>("id").unwrap(), u64::MAX);
    assert!(row.record("tracks").is_ok());
}

#[test]
fn unsupported_tree_branch_names_are_reported_without_publication() {
    let directory = TestDirectory::new();
    let path = directory.0.join("unsupported.root");
    let input = froot::open("tests/fixtures/physics_split/events.root").unwrap();
    let source = input.tree("events").unwrap();
    let mut output = froot::create(&path).unwrap();
    let error = output.create_tree("events", source.schema()).err().unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.field_name(), Some(b"p4.".as_slice()));
    drop(output);
    assert!(!path.exists());
}

#[test]
fn tree_skim_keeps_fixed_branch_dimensions() {
    let directory = TestDirectory::new();
    let path = directory.0.join("fixed-skim.root");
    let input = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/ttree_i32/mixed.root"
    ))
    .unwrap();
    let source = input.tree("events").unwrap();
    let row = source.rows().unwrap().next().unwrap().unwrap();
    let original = row.schema().field_named(b"fixed").unwrap().unwrap();
    let mut output = froot::create(&path).unwrap();
    output
        .create_tree("events", source.schema())
        .unwrap()
        .append(&row)
        .unwrap();
    output.finish().unwrap();
    let file = froot::open(&path).unwrap();
    let recovered = file
        .tree("events")
        .unwrap()
        .rows()
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let fixed = recovered.schema().field_named(b"fixed").unwrap().unwrap();
    assert_eq!(
        recovered.view().fixed_array(&fixed).unwrap().dimensions(),
        original.dimensions().unwrap()
    );
    assert_eq!(
        recovered.view().fixed_array(&fixed).unwrap().values(),
        row.view().fixed_array(&original).unwrap().values()
    );
}

#[test]
fn tree_skim_preserves_literal_branch_names() {
    let directory = TestDirectory::new();
    let path = directory.0.join("literal-skim.root");
    let name = b"detector/readout:energy;2";
    let mut source = froot::FileWriter::new_scalar_tree(
        std::io::Cursor::new(Vec::new()),
        b"events",
        name,
        PrimitiveType::I32,
        options(),
    )
    .unwrap();
    source.append(&[123]).unwrap();
    let bytes = source.finish().unwrap().destination.into_inner();
    let input =
        RootFile::from_source(froot::io::MemorySource::new(bytes), ReadOptions::default()).unwrap();
    let tree = input.tree("events").unwrap();
    let mut output = froot::create(&path).unwrap();
    let mut skim = output.create_tree("events", tree.schema()).unwrap();
    skim.append(&tree.rows().unwrap().next().unwrap().unwrap())
        .unwrap();
    output.finish().unwrap();
    let file = froot::open(&path).unwrap();
    assert_eq!(
        file.tree("events")
            .unwrap()
            .branch::<i32>(name)
            .unwrap()
            .into_iter()
            .next()
            .unwrap()
            .unwrap(),
        123
    );
}

#[test]
fn mixed_path_publication_requires_a_successful_common_finish() {
    let directory = TestDirectory::new();
    let fields = [RNTupleWriteField::Native(RNTupleFieldTarget {
        name: b"value",
        primitive: PrimitiveType::I32,
        dimensions: &[],
    })];
    for cancel in [false, true] {
        let path = directory.0.join(if cancel {
            "cancelled.root"
        } else {
            "mixed.root"
        });
        let token = CancellationToken::new();
        let mut writer =
            PathWriter::create(&path, options().with_cancellation(token.clone())).unwrap();
        let tree = stage_values(&mut writer, &[3, 5]);
        let rntuple = writer
            .add_rntuple(
                &writer.root(),
                b"modern",
                RNTupleWriteTarget {
                    fields: &fields,
                    page_entries: 2,
                    cluster_entries: 3,
                    registry: None,
                },
            )
            .unwrap();
        writer
            .append_rntuple(
                &rntuple,
                &[RNTupleInput::Native(FieldValues::Scalar(
                    PrimitiveSlice::I32(&[7, 11]),
                ))],
            )
            .unwrap();
        writer
            .create_rntuple_attribute_set(&rntuple, b"quality", &fields)
            .unwrap();
        writer
            .append_rntuple_attribute(
                &rntuple,
                b"quality",
                0,
                2,
                &[RNTupleInput::Native(FieldValues::Scalar(
                    PrimitiveSlice::I32(&[42]),
                ))],
            )
            .unwrap();
        writer.flush().unwrap();
        assert!(!path.exists());
        let budget = writer.memory_budget();
        budget.set_limit(budget.snapshot().retained_bytes).unwrap();
        if cancel {
            token.cancel();
            let error = writer.finish().err().unwrap();
            assert_eq!(error.error.kind, ErrorKind::Cancelled);
            assert!(!path.exists());
        } else {
            let receipt = writer.finish().unwrap();
            assert_eq!(receipt.entries(&tree).unwrap(), 2);
            assert_eq!(receipt.rntuple_entries(&rntuple).unwrap(), 2);
            assert_eq!(read_values(&path), [3, 5]);
            let file = RootFile::open(path, ReadOptions::with_budget(200_000).unwrap()).unwrap();
            let keys = file.key_catalog();
            let ntuple = file
                .open_rntuple(&keys.key_latest(b"modern").unwrap().unwrap())
                .unwrap();
            assert_eq!(ntuple.entries(), 2);
            assert!(keys.key_latest(b"quality").unwrap().is_none());
            let set = ntuple.open_attribute_set("quality").unwrap().unwrap();
            let batch = set
                .reader(0..1, 1, 4096)
                .unwrap()
                .try_next_batch()
                .unwrap()
                .unwrap();
            assert_eq!(batch.range(0).unwrap(), 0..2);
            let records = batch.records();
            let value = records.field_named(b"value").unwrap().unwrap();
            assert_eq!(records.row(0).unwrap().i32(&value).unwrap(), 42);
        }
    }
}

#[test]
fn insufficient_path_workspace_leaves_the_directory_untouched() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    let error = PathWriter::create(&target, WriteOptions::new(4096, 3).unwrap())
        .err()
        .unwrap();
    assert_eq!(error.error.kind, ErrorKind::ResourceLimit);
    assert_eq!(error.progress.write.stage, WriteStage::Untouched);
    assert!(!error.progress.path_published());
    assert!(error.staging_path.is_none());
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 0);
}

#[test]
#[cfg(target_os = "linux")]
fn durable_finish_syncs_the_file_and_containing_directory() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    let mut writer =
        PathWriter::create(&target, options().with_durability(Durability::Published)).unwrap();
    let tree = stage_values(&mut writer, &[2, 3, 5]);
    writer.flush().unwrap();
    assert!(!target.exists());

    let receipt = writer.finish().unwrap();
    assert_eq!(receipt.progress.write.stage, WriteStage::FileSynced);
    assert!(receipt.progress.path_published());
    assert!(receipt.progress.directory_synced());
    assert_eq!(receipt.entries(&tree).unwrap(), 3);
    assert_eq!(read_values(&target), [2, 3, 5]);
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[cfg(windows)]
#[test]
fn unsupported_directory_sync_leaves_an_existing_file_untouched() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    fs::write(&target, b"previous").unwrap();
    let result = PathWriter::create(&target, options().with_durability(Durability::Published));
    let error = result.err().unwrap();
    assert_eq!(error.error.kind, ErrorKind::Unsupported);
    assert!(!error.progress.path_published());
    assert_eq!(fs::read(&target).unwrap(), b"previous");
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn supplied_file_sync_returns_the_written_file() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .unwrap();
    let mut writer = MultiFileWriter::new_with_sync(
        file,
        options().with_durability(Durability::FileSync),
        |file| file.sync_all(),
    )
    .unwrap();
    let tree = writer
        .add_scalar_tree(&writer.root(), b"events", b"value.I", PrimitiveType::I32)
        .unwrap();
    writer
        .append_scalars(&tree, PrimitiveSlice::I32(&[2, 3, 5]))
        .unwrap();
    let receipt = writer.finish().unwrap();
    assert_eq!(receipt.progress.stage, WriteStage::FileSynced);
    assert_eq!(
        receipt.destination.metadata().unwrap().len(),
        receipt.extent
    );
    assert_eq!(read_values(&target), [2, 3, 5]);
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn finish_refuses_a_target_created_after_the_writer_opens() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    let mut writer = PathWriter::create(&target, options()).unwrap();
    let tree = writer
        .add_scalar_tree(&writer.root(), b"events", b"value", PrimitiveType::I32)
        .unwrap();
    writer
        .append_scalars(&tree, PrimitiveSlice::I32(&[2, 3, 5]))
        .unwrap();
    writer.flush().unwrap();
    assert!(!target.exists());

    let other_path = target.clone();
    std::thread::spawn(move || fs::write(other_path, b"winner").unwrap())
        .join()
        .unwrap();
    let error = writer.finish().err().unwrap();
    assert_eq!(error.progress.write.stage, WriteStage::Flushed);
    assert_eq!(error.progress.write.accepted_entries, 3);
    assert!(!error.progress.path_published());
    let cause = std::error::Error::source(&**error.error)
        .unwrap()
        .downcast_ref::<io::Error>()
        .unwrap();
    assert_eq!(cause.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(target).unwrap(), b"winner");
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn exclusive_create_and_publication_race_has_one_winner() {
    let directory = TestDirectory::new();
    for index in 0..12 {
        let path = directory.0.join(format!("{index}.root"));
        let mut writer = PathWriter::create(&path, options()).unwrap();
        stage_values(&mut writer, &[2, 3, 5]);
        let gate = Barrier::new(2);
        let (finish, competitor) = std::thread::scope(|scope| {
            let handle = scope.spawn(|| {
                gate.wait();
                let mut candidate = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)?;
                candidate.write_all(b"winner")
            });
            gate.wait();
            (writer.finish(), handle.join().unwrap())
        });
        match (finish, competitor) {
            (Ok(finished), Err(error)) => {
                assert!(finished.progress.path_published());
                assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
                assert_eq!(read_values(&path), [2, 3, 5]);
            }
            (Err(error), Ok(())) => {
                assert!(!error.progress.path_published());
                assert_eq!(error.progress.write.stage, WriteStage::Flushed);
                assert_eq!(fs::read(path).unwrap(), b"winner");
            }
            _ => panic!("expected exactly one successful publisher"),
        }
    }
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 12);
}

#[test]
fn replacement_readers_see_complete_old_or_new_files() {
    let directory = TestDirectory::new();
    let path = directory.0.join("events.root");
    let mut writer = PathWriter::create(&path, options()).unwrap();
    stage_values(&mut writer, &[10]);
    writer.finish().unwrap();
    let mut old = fs::File::open(&path).unwrap();
    let original = fs::read(&path).unwrap();
    assert_eq!(read_values(&path), [10]);

    let ready = Barrier::new(2);
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let observer = scope.spawn(|| {
            ready.wait();
            while !done.load(Ordering::Acquire) {
                let values = read_values(&path);
                assert!(values == [10] || values == [20, 30]);
            }
            assert_eq!(read_values(&path), [20, 30]);
        });
        ready.wait();
        let publish = || {
            for index in 0..12 {
                let options = PathWriteOptions::new(options())
                    .with_replace_policy(ReplacePolicy::ReplaceExisting);
                let mut replacement = PathWriter::create(&path, options)?;
                let values: &[i32] = if index % 2 == 0 { &[10] } else { &[20, 30] };
                stage_values(&mut replacement, values);
                replacement.finish()?;
            }
            Ok::<_, froot::PathWriteError>(())
        };
        let result = std::panic::catch_unwind(publish);
        done.store(true, Ordering::Release);
        result.unwrap().unwrap();
        observer.join().unwrap();
    });
    let mut old_bytes = Vec::new();
    old.read_to_end(&mut old_bytes).unwrap();
    assert_eq!(old_bytes, original);
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn drop_and_abort_preserve_the_target_and_clean_only_owned_staging() {
    let directory = TestDirectory::new();
    let target = directory.0.join("events.root");
    let other = directory.0.join("unrelated.root");
    fs::write(&target, b"existing target").unwrap();
    fs::write(&other, b"unrelated file").unwrap();
    let replacement =
        || PathWriteOptions::new(options()).with_replace_policy(ReplacePolicy::ReplaceExisting);

    let mut dropped = PathWriter::create(&target, replacement()).unwrap();
    stage_values(&mut dropped, &[55]);
    dropped.flush().unwrap();
    drop(dropped);
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 2);

    let mut aborted = PathWriter::create(&target, replacement()).unwrap();
    stage_values(&mut aborted, &[55]);
    let receipt = aborted.abort().unwrap();
    assert!(!receipt.progress.path_published());
    assert_eq!(receipt.progress.write.stage, WriteStage::Incomplete);
    assert!(receipt.staging_path.is_none());
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 2);

    let retained = PathWriter::create(&target, replacement().with_retained_staging())
        .unwrap()
        .abort()
        .unwrap();
    // The platform may expose the same temporary directory through an alias.
    let staging = fs::canonicalize(retained.staging_path.unwrap()).unwrap();
    let target = fs::canonicalize(target).unwrap();
    assert_eq!(staging.parent(), target.parent());
    assert_ne!(staging, target);
    assert!(fs::metadata(staging).unwrap().is_file());
    assert_eq!(fs::read(&target).unwrap(), b"existing target");
    assert_eq!(fs::read(other).unwrap(), b"unrelated file");
}

#[test]
fn root_readback_outputs_are_published_by_both_policies() {
    const VALUES: &[i32] = &[
        0,
        -1,
        1,
        i32::MIN,
        i32::MAX,
        42,
        -42,
        100,
        -100,
        7,
        8,
        9,
        10,
        11,
        12,
        13,
        14,
        15,
        16,
    ];
    let directory = TestDirectory::new();
    let externally_verified = std::env::var_os("FROOT_PATH_WRITER_OUTPUT").map(PathBuf::from);
    let output = externally_verified.as_deref().unwrap_or(&directory.0);
    for (name, policy, durability, values) in [
        (
            "created.root",
            ReplacePolicy::RefuseExisting,
            Durability::FileSync,
            &VALUES[..6],
        ),
        (
            "replacement.root",
            ReplacePolicy::ReplaceExisting,
            if cfg!(target_os = "linux") {
                Durability::Published
            } else {
                Durability::FileSync
            },
            VALUES,
        ),
    ] {
        let target = output.join(name);
        if policy == ReplacePolicy::ReplaceExisting {
            fs::write(&target, b"old contents").unwrap();
        }
        let mut writer = PathWriter::create(
            &target,
            PathWriteOptions::new(options().with_durability(durability))
                .with_replace_policy(policy),
        )
        .unwrap();
        let tree = stage_values(&mut writer, values);
        let receipt = writer.finish().unwrap();
        assert!(receipt.progress.path_published());
        assert_eq!(receipt.progress.write.stage, WriteStage::FileSynced);
        assert_eq!(
            receipt.progress.directory_synced(),
            durability == Durability::Published
        );
        assert_eq!(receipt.entries(&tree).unwrap(), values.len() as u64);
        assert_eq!(receipt.extent(), fs::metadata(&target).unwrap().len());
        assert_eq!(receipt.file_version(), 64004);
        assert_eq!(read_values(&target), values);
    }
    assert_eq!(fs::read_dir(output).unwrap().count(), 2);
}
