use froot::io::MemorySource;
use froot::{
    CountedBranch, CountedTreeWriter, Durability, EncodeTarget, EncoderRegistry, ErrorKind,
    FileWriter, KeyCycle, MultiFileWriter, PrimitiveSlice, PrimitiveType, ReadOptions, RootFile,
    StringEncoding, TreeWriteTarget, WriteCompression, WriteOptions, WriteStage, WriterState,
};
use std::io::{self, Cursor};

#[test]
fn generic_supplied_writers_refuse_sync_requests_before_writing() {
    let options = || {
        WriteOptions::new(1_000_000, 3)
            .unwrap()
            .with_durability(Durability::FileSync)
    };
    let destination = || Cursor::new(Vec::new());
    let branch = CountedBranch {
        name: b"value",
        primitive: PrimitiveType::I32,
        inner_dimensions: &[],
        basket_entries: 3,
    };
    for failure in [
        MultiFileWriter::new(destination(), options())
            .err()
            .unwrap(),
        FileWriter::new(destination(), b"events", b"value", options())
            .err()
            .unwrap(),
        CountedTreeWriter::new(destination(), b"events", b"count", &[branch], options())
            .err()
            .unwrap(),
    ] {
        assert_eq!(failure.error.kind, ErrorKind::Unsupported);
        assert_eq!(failure.progress.stage, WriteStage::Untouched);
        assert!(failure.destination.into_inner().is_empty());
    }
}

#[test]
fn supplied_sync_failures_return_the_destination_and_achieved_stage() {
    let options = |mode| {
        WriteOptions::new(1_000_000, 3)
            .unwrap()
            .with_durability(mode)
    };
    let destination = || Cursor::new(Vec::new());
    let unsupported =
        MultiFileWriter::new_with_sync(destination(), options(Durability::Published), |_| {
            panic!("directory sync requires a path")
        })
        .err()
        .unwrap();
    assert_eq!(unsupported.error.kind, ErrorKind::Unsupported);
    assert_eq!(unsupported.progress.stage, WriteStage::Untouched);
    assert!(unsupported.destination.into_inner().is_empty());

    let unsupported =
        MultiFileWriter::new_with_sync(destination(), options(Durability::FileSync), |_| {
            Err(io::ErrorKind::Unsupported.into())
        })
        .err()
        .unwrap();
    assert_eq!(unsupported.error.kind, ErrorKind::Unsupported);
    assert_eq!(unsupported.progress.stage, WriteStage::Untouched);
    assert!(unsupported.destination.into_inner().is_empty());

    let mut writer =
        MultiFileWriter::new_with_sync(destination(), options(Durability::FileSync), |sink| {
            if sink.get_ref().is_empty() {
                Ok(())
            } else {
                Err(io::ErrorKind::PermissionDenied.into())
            }
        })
        .unwrap();
    let tree = writer
        .add_scalar_tree(&writer.root(), b"events", b"count", PrimitiveType::I32)
        .unwrap();
    writer
        .append_scalars(&tree, PrimitiveSlice::I32(&[2, 3, 5]))
        .unwrap();
    writer.flush().unwrap();
    let failure = writer.finish().err().unwrap();
    let cause = std::error::Error::source(&*failure.error)
        .unwrap()
        .downcast_ref::<io::Error>()
        .unwrap();
    assert_eq!(cause.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(failure.progress.stage, WriteStage::Flushed);
    let bytes = failure.destination.into_inner();
    assert_eq!(failure.progress.extent, Some(bytes.len() as u64));
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(tree.entries(), 3);
}

#[test]
fn interleaved_trees_finish_in_one_file() {
    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(1_000_000, 2).unwrap(),
    )
    .unwrap();
    let root = writer.root();
    let first = writer
        .add_scalar_tree(&root, b"first", b"value", PrimitiveType::I32)
        .unwrap();
    writer
        .append_scalars(&first, PrimitiveSlice::I32(&[1]))
        .unwrap();
    let second = writer
        .add_scalar_tree(&root, b"second", b"value", PrimitiveType::I32)
        .unwrap();
    writer
        .append_scalars(&second, PrimitiveSlice::I32(&[20, 30]))
        .unwrap();
    writer
        .append_scalars(&first, PrimitiveSlice::I32(&[2, 3]))
        .unwrap();
    let done = writer.finish().unwrap();
    assert_eq!(done.progress.accepted_entries, 5);
    let bytes = done.destination.into_inner();
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    assert_eq!(keys.keys().count(), 2);
    for (name, expected) in [
        (b"first".as_slice(), &[1, 2, 3][..]),
        (b"second", &[20, 30]),
    ] {
        let tree = file
            .open_tree(&keys.key_latest(name).unwrap().unwrap())
            .unwrap();
        let field = tree.schema().field_named(b"value").unwrap().unwrap();
        let plan = tree.prepare(&field).unwrap();
        let mut reader = plan.reader(0..tree.entries(), 10, 40).unwrap();
        let batch = reader.try_next_batch().unwrap().unwrap();
        assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), expected);
        assert!(reader.try_next_batch().unwrap().is_none());
    }
}

#[test]
fn key_and_tree_additions_use_one_retryable_budget() {
    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(1_000_000, 2).unwrap(),
    )
    .unwrap();
    let root = writer.root();
    let tree = writer
        .add_scalar_tree(&root, b"events", b"x", PrimitiveType::I32)
        .unwrap();
    let budget = writer.memory_budget();
    let before = budget.snapshot();
    budget.set_limit(before.retained_bytes).unwrap();
    let error = writer.add_directory(&root, b"retry").err().unwrap();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    let error = writer
        .append_scalars(&tree, PrimitiveSlice::I32(&[3]))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(writer.entries(&tree).unwrap(), 0);
    assert_eq!(budget.snapshot().retained_bytes, before.retained_bytes);
    budget.set_limit(before.limit_bytes).unwrap();
    writer.add_directory(&root, b"retry").unwrap();
    writer
        .append_scalars(&tree, PrimitiveSlice::I32(&[3]))
        .unwrap();
    budget.set_limit(budget.snapshot().retained_bytes).unwrap();
    let done = writer.finish().unwrap();
    assert_eq!(done.entries(&tree).unwrap(), 1);
    assert!(budget.snapshot().retained_bytes < before.retained_bytes);
}

#[test]
fn standalone_keys_can_reserve_output_across_the_wide_position_transition() {
    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(1_000_000, 2).unwrap(),
    )
    .unwrap();
    let root = writer.root();
    let mut registry = EncoderRegistry::standard();
    registry
        .register_string(StringEncoding::TString, 1_050_000_000)
        .unwrap();
    let target = EncodeTarget::string(StringEncoding::TString);
    writer
        .add_object(&root, b"first", target, &registry)
        .unwrap();
    writer
        .add_object(&root, b"second", target, &registry)
        .unwrap();
    assert_eq!(writer.state(), WriterState::Open);
    writer
        .add_scalar_tree(&root, b"events", b"x", PrimitiveType::I32)
        .unwrap();
    writer.abort().unwrap();
}

#[test]
fn output_failure_in_one_tree_poison_all_handles() {
    use froot::WriteStage;
    use std::cell::Cell;
    use std::io::{self, Seek, SeekFrom, Write};
    use std::rc::Rc;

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
        fn write(&mut self, input: &[u8]) -> io::Result<usize> {
            if self.fail.get() {
                return Err(io::Error::other("injected destination failure"));
            }
            self.bytes.write(input)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.bytes.flush()
        }
    }
    let fail = Rc::new(Cell::new(false));
    let sink = Sink {
        bytes: Cursor::new(Vec::new()),
        fail: fail.clone(),
    };
    let mut writer = MultiFileWriter::new(sink, WriteOptions::new(1_000_000, 1).unwrap()).unwrap();
    let root = writer.root();
    let first = writer
        .add_scalar_tree(&root, b"first", b"x", PrimitiveType::I32)
        .unwrap();
    let second = writer
        .add_scalar_tree(&root, b"second", b"x", PrimitiveType::I32)
        .unwrap();
    writer
        .append_scalars(&first, PrimitiveSlice::I32(&[1]))
        .unwrap();
    let rejected = writer
        .append_scalars(&second, PrimitiveSlice::F32(&[2.0]))
        .unwrap_err();
    assert_eq!(rejected.kind, ErrorKind::InvalidRequest);
    assert_eq!(rejected.progress().unwrap().accepted_entries, 1);
    assert_eq!(writer.state(), WriterState::Open);
    fail.set(true);
    let first_failure = writer
        .append_scalars(&second, PrimitiveSlice::I32(&[2]))
        .unwrap_err();
    assert_eq!(first_failure.kind, ErrorKind::Io);
    assert_eq!(writer.state(), WriterState::Failed);
    fail.set(false);
    let retry = writer
        .append_scalars(&first, PrimitiveSlice::I32(&[3]))
        .unwrap_err();
    assert_eq!(retry.offset, first_failure.offset);
    let terminal = writer.finish().err().unwrap();
    assert_eq!(terminal.error.offset, first_failure.offset);
    assert_eq!(terminal.progress.stage, WriteStage::Incomplete);
    assert!(terminal.progress.extent.is_none());
}

#[test]
fn conflicting_class_declarations_are_rejected_before_inserting_a_key() {
    use froot::{
        ClassDeclaration, EncodeContext, EncodeRequest, EncoderCapabilities, EncoderFactory,
        EncoderFraming, EncoderPlan, Error, FieldType, MemberDeclaration, PreparedEncoder,
        RNTupleWriteField, RNTupleWriteTarget, RecordField, RecordView, RegistrationPolicy,
        ScalarValue, Schema, UserInfoBuilder,
    };
    use std::rc::Rc;

    const CLASS: &[u8] = b"ExternalId";
    const MEMBERS: &[MemberDeclaration] =
        &[MemberDeclaration::scalar(b"id", b"", PrimitiveType::I32)];
    static FIRST: ClassDeclaration = ClassDeclaration::new(CLASS, 1, 111, MEMBERS);
    static CONFLICT: ClassDeclaration = ClassDeclaration::new(CLASS, 1, 222, MEMBERS);

    struct Id;
    impl EncoderPlan for Id {
        fn encode(
            &self,
            input: RecordView<'_>,
            output: &mut EncodeContext<'_>,
        ) -> Result<(), Error> {
            let field = input.field_named(b"id")?.unwrap();
            output.write_u32(input.i32(&field)? as u32)
        }
    }
    impl EncoderFactory for Id {
        fn prepare(&self, request: &EncodeRequest<'_>) -> Result<PreparedEncoder, Error> {
            let field = RecordField {
                name: b"id",
                value: FieldType::Primitive(PrimitiveType::I32),
            };
            let schema = Schema::record(&request.memory_budget(), CLASS, &[field])?;
            request.finish(
                schema,
                EncoderFraming::Counted,
                EncoderCapabilities::OBJECTWISE,
                4,
                &[],
                Id,
            )
        }
    }
    let registry = |class| {
        let mut registry = EncoderRegistry::standard();
        registry
            .register_declared(class, &[], Rc::new(Id), RegistrationPolicy::RejectConflict)
            .unwrap();
        registry
    };
    let original = registry(&FIRST);
    let conflict = registry(&CONFLICT);
    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(1_000_000, 2).unwrap(),
    )
    .unwrap();
    let root = writer.root();
    let target = EncodeTarget::objectwise(CLASS, 1);
    writer
        .add_tree(
            &root,
            b"first",
            b"id",
            TreeWriteTarget::Record {
                target,
                registry: &original,
            },
        )
        .unwrap();
    let before = writer.accounting().retained_bytes;
    let error = writer
        .add_object(&root, b"second", target, &conflict)
        .err()
        .unwrap();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    assert_eq!(error.context, "conflicting file StreamerInfo declaration");
    assert_eq!(writer.accounting().retained_bytes, before);
    let fields = [RNTupleWriteField::CustomStreamed {
        name: b"record",
        target,
    }];
    let modern = RNTupleWriteTarget {
        fields: &fields,
        page_entries: 2,
        cluster_entries: 4,
        registry: Some(&original),
    };
    let incompatible = RNTupleWriteTarget {
        registry: Some(&conflict),
        ..modern
    };
    assert_eq!(
        writer
            .add_rntuple(&root, b"modern", incompatible)
            .err()
            .unwrap()
            .context,
        "conflicting file StreamerInfo declaration"
    );
    assert_eq!(writer.accounting().retained_bytes, before);
    writer
        .add_tree(
            &root,
            b"second",
            b"id",
            TreeWriteTarget::Record {
                target,
                registry: &original,
            },
        )
        .unwrap();
    writer.finish().unwrap();

    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(1_000_000, 2).unwrap(),
    )
    .unwrap();
    let root = writer.root();
    writer.add_rntuple(&root, b"modern", modern).unwrap();
    let tree = writer
        .add_scalar_tree(&root, b"legacy", b"value", PrimitiveType::I32)
        .unwrap();
    let mut info = UserInfoBuilder::new(b"parameters");
    let tag = info
        .add_parameter(
            EncodeTarget::objectwise(b"TParameter<float>", 2),
            b"tag",
            ScalarValue::F32(2.0),
        )
        .unwrap();
    info.push(&tag, b"").unwrap();
    writer.set_user_info(&tree, Some(&info)).unwrap();
    let before = writer.accounting().retained_bytes;
    let error = writer
        .add_tree(
            &root,
            b"classic",
            b"id",
            TreeWriteTarget::Record {
                target,
                registry: &conflict,
            },
        )
        .err()
        .unwrap();
    assert_eq!(error.context, "conflicting file StreamerInfo declaration");
    let error = writer
        .add_rntuple(&root, b"another", incompatible)
        .err()
        .unwrap();
    assert_eq!(error.context, "conflicting file StreamerInfo declaration");
    assert_eq!(writer.accounting().retained_bytes, before);
    writer.add_rntuple(&root, b"another", modern).unwrap();
    writer.finish().unwrap();
}

#[test]
fn nested_directories_and_cycles_have_a_shared_namespace() {
    let mut profiles = vec![("raw", WriteCompression::Raw)];
    if cfg!(feature = "zlib") {
        profiles.push(("zlib", WriteCompression::Zlib { level: 1 }));
    }
    for (name, compression) in profiles {
        let options = WriteOptions::new(3_000_000, 2)
            .unwrap()
            .with_compression(compression);
        let mut writer = MultiFileWriter::new(Cursor::new(Vec::new()), options).unwrap();
        let root = writer.root();
        let top = writer.add_directory(&root, b"analysis").unwrap();
        let nested = writer.add_directory(&top, b"nested").unwrap();
        writer.add_directory(&top, b"empty").unwrap();
        let mut registry = EncoderRegistry::standard();
        registry
            .register_string(StringEncoding::TString, 64)
            .unwrap();
        let encoding = EncodeTarget::string(StringEncoding::TString);
        let metadata = writer
            .add_object(&root, b"description", encoding, &registry)
            .unwrap();
        writer.write_string(&metadata, b"run\0alpha").unwrap();
        let nested_metadata = writer
            .add_object(&nested, b"description", encoding, &registry)
            .unwrap();
        writer
            .write_string(&nested_metadata, b"nested\xff")
            .unwrap();
        let scalar = || TreeWriteTarget::Scalar(PrimitiveType::I32);
        let latest = writer
            .add_tree_with_cycle(&nested, b"events", b"x", scalar(), KeyCycle::Exact(7))
            .unwrap();
        let first = writer
            .add_tree_with_cycle(&nested, b"events", b"x", scalar(), KeyCycle::Exact(1))
            .unwrap();
        let next = writer
            .add_tree_with_cycle(&nested, b"events", b"x", scalar(), KeyCycle::Next)
            .unwrap();
        let maximum = writer
            .add_tree_with_cycle(&nested, b"edge", b"x", scalar(), KeyCycle::Exact(i16::MAX))
            .unwrap();
        let duplicate = writer
            .add_tree(&nested, b"description", b"x", scalar())
            .err()
            .unwrap();
        assert_eq!(duplicate.kind, ErrorKind::InvalidRequest);
        let collision = writer.add_directory(&nested, b"events").err().unwrap();
        assert_eq!(collision.kind, ErrorKind::InvalidRequest);
        for (key, cycle) in [
            (b"analysis".as_slice(), KeyCycle::Next),
            (b"bad", KeyCycle::Exact(0)),
            (b"bad", KeyCycle::Exact(-1)),
        ] {
            let error = writer
                .add_tree_with_cycle(&root, key, b"x", scalar(), cycle)
                .err()
                .unwrap();
            assert_eq!(error.kind, ErrorKind::InvalidRequest);
        }
        for (key, cycle) in [
            (b"events".as_slice(), KeyCycle::Exact(1)),
            (b"edge", KeyCycle::Next),
        ] {
            assert_eq!(
                writer
                    .add_tree_with_cycle(&nested, key, b"x", scalar(), cycle)
                    .err()
                    .unwrap()
                    .kind,
                ErrorKind::InvalidRequest
            );
        }
        let caller = MultiFileWriter::new(
            Cursor::new(Vec::new()),
            WriteOptions::new(100_000, 1).unwrap(),
        )
        .unwrap();
        assert_eq!(
            writer
                .add_directory(&caller.root(), b"foreign")
                .err()
                .unwrap()
                .kind,
            ErrorKind::InvalidHandle
        );
        assert_eq!(
            caller.entries(&next).unwrap_err().kind,
            ErrorKind::InvalidHandle
        );
        writer
            .append_scalars(&first, PrimitiveSlice::I32(&[11]))
            .unwrap();
        writer
            .append_scalars(&next, PrimitiveSlice::I32(&[80, 81, 82]))
            .unwrap();
        writer.flush().unwrap();
        writer
            .append_scalars(&latest, PrimitiveSlice::I32(&[70, 71]))
            .unwrap();
        assert_eq!(writer.state(), WriterState::Open);
        let done = writer.finish().unwrap();
        assert_eq!(done.progress.accepted_entries, 6);
        assert_eq!(done.entries(&latest).unwrap(), 2);
        assert_eq!(done.entries(&maximum).unwrap(), 0);
        assert_eq!(done.entries(&next).unwrap(), 3);
        let bytes = done.destination.into_inner();
        if let Some(path) = std::env::var_os("FROOT_MULTI_OUTPUT") {
            std::fs::write(
                std::path::Path::new(&path).join(format!("{name}.root")),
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
        let top_key = root.key_exact(b"analysis", 1).unwrap().unwrap();
        assert_eq!(top_key.parent_offset(), root.offset());
        let top = root.open_directory(&top_key).unwrap();
        let empty = top
            .open_directory(&top.key_latest(b"empty").unwrap().unwrap())
            .unwrap();
        assert_eq!(empty.keys().count(), 0);
        let nested = top
            .open_directory(&top.key_latest(b"nested").unwrap().unwrap())
            .unwrap();
        assert_eq!(
            nested
                .keys()
                .map(|key| key.unwrap().cycle())
                .collect::<Vec<_>>(),
            [1, i16::MAX, 8, 7, 1]
        );
        let newest = nested.key_latest(b"events").unwrap().unwrap();
        assert_eq!(newest.parent_offset(), nested.offset());
        assert_eq!(newest.class_name(), b"TTree");
        assert_eq!(newest.stored_cycle(), 8);
        assert_eq!(nested.tree("events").unwrap().entries(), 3);
        assert_eq!(
            nested
                .key_exact(b"events", 7)
                .unwrap()
                .unwrap()
                .stored_cycle(),
            7
        );
        assert!(nested.key_exact(b"events", 2).unwrap().is_none());
    }
}
