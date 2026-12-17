use froot::io::MemorySource;
use froot::{DecoderRegistry, ReadOptions, RootFile};
use std::{cell::Cell, rc::Rc};
const EVENTS: &[u8] = include_bytes!("fixtures/physics_events/events.root");

#[test]
fn read_every_unsplit_physics_member_across_basket_boundaries() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(200_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(tree.entries(), 19);
    let field = tree.schema().field_named(b"p4").unwrap().unwrap();
    let plan = tree
        .prepare_with_registry(&field, &DecoderRegistry::standard())
        .unwrap();
    let field = plan.field().clone();
    assert!(plan.explain().basket_count > 2);
    let mut reader = plan.reader(0..19, 6, 10_000).unwrap();
    let mut seen = 0;
    let mut retained = Vec::new();
    for result in reader.batches() {
        let batch = result.unwrap();
        assert_eq!(batch.entry_range().start, seen);
        let columns = batch.column(&field).unwrap().as_record().unwrap();
        let energy = columns.field_named(b"fE").unwrap().unwrap();
        let energies = columns.column(&energy).unwrap().as_f64().unwrap();
        for (row, &energy) in energies.iter().enumerate() {
            let entry = batch.entry_at(row).unwrap();
            assert_eq!(energy, entry as f64 + 10.5);
            let value = batch.row(row).unwrap().record(&field).unwrap();
            let base = value
                .record(&value.field_named(b"TObject").unwrap().unwrap())
                .unwrap();
            assert_eq!(
                base.u32(&base.field_named(b"fUniqueID").unwrap().unwrap())
                    .unwrap(),
                17 + entry as u32
            );
            assert_eq!(
                base.u32(&base.field_named(b"fBits").unwrap().unwrap())
                    .unwrap(),
                0
            );
            let p = value
                .record(&value.field_named(b"fP").unwrap().unwrap())
                .unwrap();
            for (name, expected) in [
                (b"fX", entry as f64 + 0.25),
                (b"fY", -(entry as f64) - 0.5),
                (b"fZ", entry as f64 + 0.75),
            ] {
                assert_eq!(
                    p.f64(&p.field_named(name).unwrap().unwrap()).unwrap(),
                    expected
                );
            }
            let nested_base = p
                .record(&p.field_named(b"TObject").unwrap().unwrap())
                .unwrap();
            for name in [b"fUniqueID".as_slice(), b"fBits"] {
                assert_eq!(
                    nested_base
                        .u32(&nested_base.field_named(name).unwrap().unwrap())
                        .unwrap(),
                    0
                );
            }
        }
        seen += batch.len() as u64;
        retained.push(batch);
    }
    assert_eq!(seen, 19);
    drop(reader);
    drop(plan);
    drop(tree);
    drop(keys);
    drop(file);
    assert_eq!(
        retained[0]
            .row(0)
            .unwrap()
            .record(&field)
            .unwrap()
            .f64(
                &field
                    .children()
                    .unwrap()
                    .find(|f| f.name() == b"fE")
                    .unwrap()
            )
            .unwrap(),
        10.5
    );
}

#[test]
fn vector_subranges_empty_trees_and_unselected_object_siblings_preserve_entry_coordinates() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(200_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let physical = tree.schema().field_named(b"v3").unwrap().unwrap();
    let plan = tree.prepare(&physical).unwrap();
    assert_eq!(plan.source_class().unwrap().version(), 3);
    assert_eq!(
        plan.source_class().unwrap().catalog().schema_rules().len(),
        2
    );
    let field = plan.field();
    let mut reader = plan.reader(2..17, 6, 10_000).unwrap();
    let mut next = 2;
    for result in reader.batches() {
        let batch = result.unwrap();
        assert_eq!(batch.entry_range(), next..(next + batch.len() as u64));
        assert_eq!(batch.source_field().name(), b"v3");
        assert_eq!(batch.source_class().unwrap().checksum(), Some(0xabb6be1e));
        assert_eq!(
            batch.column(&physical).err().unwrap().kind,
            froot::ErrorKind::InvalidHandle
        );
        let columns = batch.column(field).unwrap().as_record().unwrap();
        let x = columns.field_named(b"fX").unwrap().unwrap();
        let y = columns.field_named(b"fY").unwrap().unwrap();
        let z = columns.field_named(b"fZ").unwrap().unwrap();
        let xs = columns.column(&x).unwrap().as_f64().unwrap();
        let ys = columns.column(&y).unwrap().as_f64().unwrap();
        let zs = columns.column(&z).unwrap().as_f64().unwrap();
        let base = columns
            .column(&columns.field_named(b"TObject").unwrap().unwrap())
            .unwrap()
            .as_record()
            .unwrap();
        let ids = base
            .column(&base.field_named(b"fUniqueID").unwrap().unwrap())
            .unwrap()
            .as_u32()
            .unwrap();
        let bits = base
            .column(&base.field_named(b"fBits").unwrap().unwrap())
            .unwrap()
            .as_u32()
            .unwrap();
        for i in 0..batch.len() {
            let entry = batch.entry_at(i).unwrap();
            assert_eq!(xs[i], -(entry as f64) - 0.25);
            assert_eq!(ys[i], entry as f64 + 0.5);
            assert_eq!(zs[i], -(entry as f64) - 0.75);
            assert_eq!(ids[i], entry as u32 + 23);
            assert_eq!(bits[i], 0);
        }
        next += batch.len() as u64;
    }
    assert_eq!(next, 17);
    assert!(
        plan.reader(19..19, 4, 1000)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .is_none()
    );
    let scalar = tree.schema().field_named(b"number").unwrap().unwrap();
    let scalar_plan = tree.prepare(&scalar).unwrap();
    let batch = scalar_plan
        .reader(6..10, 6, 24)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(
        batch.column(&scalar).unwrap().as_i32().unwrap(),
        &[6, 7, 8, 9]
    );
    let file = RootFile::from_source(
        MemorySource::new(include_bytes!("fixtures/physics_events/empty.root").as_slice()),
        ReadOptions::with_budget(200_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"p4").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    assert_eq!(plan.explain().basket_count, 0);
    assert!(
        plan.reader(0..0, 4, 1000)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .is_none()
    );
}

struct UnusedVersionFactory(Rc<Cell<usize>>);
impl froot::DecoderFactory for UnusedVersionFactory {
    fn prepare(
        &self,
        _: &froot::DecodeRequest<'_>,
    ) -> Result<froot::PreparedDecoder, froot::Error> {
        self.0.set(self.0.get() + 1);
        Err(froot::Error::codec(
            froot::ErrorKind::Unsupported,
            "unqualified historical version",
        ))
    }
}
#[test]
fn unsupported_nested_entry_version_stops_without_retry_skipping_or_partial_publication() {
    let mut bytes = EVENTS.to_vec();
    // Pinned manifest: second p4 basket starts at 1204; its second entry is
    // event 6. Entries are 80 bytes (16-byte class prefix + 64-byte object).
    let entry = 1204 + 71 + 80;
    bytes[entry + 36..entry + 38].copy_from_slice(&2u16.to_be_bytes()); // Nested TVector3 selector.
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(200_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let mut registry = DecoderRegistry::standard();
    let calls = Rc::new(Cell::new(0));
    registry
        .register(
            b"TVector3",
            2,
            Rc::new(UnusedVersionFactory(calls.clone())),
            froot::RegistrationPolicy::RejectConflict,
        )
        .unwrap();
    let plan = tree
        .prepare_with_registry(
            &tree.schema().field_named(b"p4").unwrap().unwrap(),
            &registry,
        )
        .unwrap();
    drop(registry);
    let mut reader = plan.reader(0..19, 4, 10_000).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    let baseline = file.accounting().retained_bytes;
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, froot::ErrorKind::Unsupported);
    let context = error.object_context().unwrap();
    assert_eq!(context.source.name(), b"TVector3");
    assert_eq!(context.source.version, Some(3));
    assert_eq!(context.observed_version, Some(2));
    assert_eq!(error.read_context.as_ref().unwrap().entries, Some(6..7));
    assert_eq!(calls.get(), 0);
    assert_eq!(file.accounting().retained_bytes, baseline);
    assert!(reader.try_next_batch().unwrap().is_none());
    assert_eq!(first.entry_range(), 0..4);
    let first_record = first.row(3).unwrap().record(plan.field()).unwrap();
    assert_eq!(
        first_record
            .f64(&first_record.field_named(b"fE").unwrap().unwrap())
            .unwrap(),
        13.5
    );
}

#[test]
fn malformed_offset_and_entry_frames_keep_source_context_and_publish_nothing() {
    for (at, value, expected) in [
        (
            248 + 471 + 8,
            71u32.to_be_bytes().to_vec(),
            froot::ErrorKind::Malformed,
        ), // Duplicate entry offset.
        (248 + 70, vec![1], froot::ErrorKind::Unsupported), // Embedded/unsupported basket flag.
        (
            248 + 71 + 16,
            0x4000_003bu32.to_be_bytes().to_vec(),
            froot::ErrorKind::Malformed,
        ), // Short object frame.
        (248 + 71 + 1, vec![b'X'], froot::ErrorKind::Unsupported), // Different runtime class.
    ] {
        let mut bytes = EVENTS.to_vec();
        bytes[at..at + value.len()].copy_from_slice(&value);
        let file = RootFile::from_source(
            MemorySource::new(bytes),
            ReadOptions::with_budget(200_000).unwrap(),
        )
        .unwrap();
        let keys = file.key_catalog();
        let tree = file
            .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let plan = tree
            .prepare(&tree.schema().field_named(b"p4").unwrap().unwrap())
            .unwrap();
        let mut reader = plan.reader(0..19, 6, 10_000).unwrap();
        let baseline = file.accounting().retained_bytes;
        let error = reader.try_next_batch().err().unwrap();
        assert_eq!(error.kind, expected, "mutation {at}: {error}");
        assert_eq!(
            error.object_context().unwrap().source.name(),
            b"TLorentzVector"
        );
        assert_eq!(error.read_context.as_ref().unwrap().field_index, Some(0));
        assert_eq!(file.accounting().retained_bytes, baseline);
        assert!(reader.try_next_batch().unwrap().is_none());
        let scalar = tree.schema().field_named(b"number").unwrap().unwrap();
        assert!(
            tree.prepare(&scalar)
                .unwrap()
                .reader(0..1, 1, 4)
                .unwrap()
                .try_next_batch()
                .is_ok()
        );
    }
}

#[test]
fn preparation_failures_retain_the_tree_field_and_class_context() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(200_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let tree = file.open_tree(&key).unwrap();
    let field = tree.schema().field_named(b"v3").unwrap().unwrap();
    let error = tree
        .prepare_with_registry(&field, &DecoderRegistry::empty())
        .err()
        .unwrap();
    assert_eq!(error.kind, froot::ErrorKind::Unsupported);
    let context = error.read_context.as_ref().unwrap();
    assert_eq!(context.dataset_key_offset, key.offset());
    assert_eq!(context.field_index, Some(1));
    assert_eq!(context.entries, None);
    let context = error.object_context().unwrap();
    assert_eq!(context.key_offset, Some(key.offset()));
    assert_eq!(context.source.name(), b"TVector3");
}

struct IncompleteCodec(Rc<Cell<usize>>);
impl froot::DecoderFactory for IncompleteCodec {
    fn prepare(
        &self,
        request: &froot::DecodeRequest<'_>,
    ) -> Result<froot::PreparedDecoder, froot::Error> {
        let schema = froot::Schema::record(
            &request.memory_budget(),
            b"external-view",
            &[froot::RecordField {
                name: b"x",
                value: froot::FieldType::Primitive(froot::PrimitiveType::F64),
            }],
        )?;
        request.finish(
            schema,
            froot::DecoderFraming::Counted,
            IncompleteCodec(self.0.clone()),
        )
    }
}
impl froot::DecoderPlan for IncompleteCodec {
    fn decode(
        &self,
        input: &mut froot::DecodeContext<'_>,
        _: &mut froot::RecordBuilder<'_>,
    ) -> Result<(), froot::Error> {
        self.0.set(self.0.get() + 1);
        input.read_bytes(34)?;
        Ok(()) // Deliberately omits the declared x value.
    }
}
#[test]
fn incomplete_external_codec_output_stops_at_its_entry_before_decoding_later_events() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(200_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let calls = Rc::new(Cell::new(0));
    let mut registry = DecoderRegistry::standard();
    registry
        .register(
            b"TVector3",
            3,
            Rc::new(IncompleteCodec(calls.clone())),
            froot::RegistrationPolicy::Replace,
        )
        .unwrap();
    let plan = tree
        .prepare_with_registry(
            &tree.schema().field_named(b"v3").unwrap().unwrap(),
            &registry,
        )
        .unwrap();
    let mut reader = plan.reader(0..19, 4, 1000).unwrap();
    let baseline = file.accounting().retained_bytes;
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, froot::ErrorKind::InvalidRequest);
    assert_eq!(calls.get(), 1);
    assert_eq!(error.read_context.as_ref().unwrap().entries, Some(0..1));
    assert_eq!(file.accounting().retained_bytes, baseline);
    assert!(reader.try_next_batch().unwrap().is_none());
}

#[test]
fn retained_record_pressure_reduces_batches_and_explicit_retry_preserves_the_next_entry() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(200_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let plan = tree
        .prepare(&tree.schema().field_named(b"p4").unwrap().unwrap())
        .unwrap();
    let mut reader = plan.reader(0..19, 6, 10_000).unwrap();
    let budget = file.memory_budget();
    let before = file.accounting().retained_bytes;
    let first = reader.try_next_batch().unwrap().unwrap();
    let output_bytes = file.accounting().retained_bytes - before;
    let at_retained = file.accounting().retained_bytes;
    let clone = first.clone();
    assert_eq!(file.accounting().retained_bytes, at_retained);
    // Output storage plus the producer's largest 499-byte basket leaves no
    // room for the six-row construction bitmap; a smaller batch must fit.
    budget.set_limit(at_retained + output_bytes + 499).unwrap();
    let second = reader.try_next_batch().unwrap().unwrap();
    assert!(second.len() < 6 && !second.is_empty());
    assert_eq!(second.entry_range().start, 6);
    let next = second.entry_range().end;
    budget
        .set_limit(file.accounting().retained_bytes + 1)
        .unwrap();
    let baseline = file.accounting().retained_bytes;
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, froot::ErrorKind::ResourceLimit);
    assert_eq!(
        error.read_context.as_ref().unwrap().entries,
        Some(next..next + 1)
    );
    assert_eq!(file.accounting().retained_bytes, baseline);
    let value = first.row(0).unwrap().record(plan.field()).unwrap();
    assert_eq!(
        value
            .f64(&value.field_named(b"fE").unwrap().unwrap())
            .unwrap(),
        10.5
    );
    drop(first);
    drop(clone);
    drop(second);
    budget.set_limit(200_000).unwrap();
    let retry = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(retry.entry_range(), next..(next + 6).min(19));
}

struct ControlledSource {
    reads: Rc<Cell<usize>>,
    fail: Rc<Cell<Option<u64>>>,
}
impl froot::io::ByteSource for ControlledSource {
    fn len(&self) -> u64 {
        EVENTS.len() as u64
    }
    fn read_exact_at(&self, offset: u64, destination: &mut [u8]) -> std::io::Result<()> {
        self.reads.set(self.reads.get() + 1);
        if self.fail.get() == Some(offset) {
            return Err(std::io::Error::other("object basket failed"));
        }
        froot::io::ByteSource::read_exact_at(&MemorySource::new(EVENTS), offset, destination)
    }
}
#[test]
fn failed_basket_io_discards_the_partial_batch_and_retained_views_do_no_io() {
    let reads = Rc::new(Cell::new(0));
    let fail = Rc::new(Cell::new(None));
    let file = RootFile::from_source(
        ControlledSource {
            reads: reads.clone(),
            fail: fail.clone(),
        },
        ReadOptions::with_budget(200_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let plan = tree
        .prepare(&tree.schema().field_named(b"p4").unwrap().unwrap())
        .unwrap();
    let field = plan.field().clone();
    let mut reader = plan.reader(0..19, 4, 10_000).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    let baseline = file.accounting().retained_bytes;
    fail.set(Some(1554)); // Third producer p4 basket, reached after entries 4,5,6.
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, froot::ErrorKind::Io);
    assert_eq!((error.offset, error.requested_bytes), (1554, 499));
    assert!(
        std::error::Error::source(&error)
            .unwrap()
            .to_string()
            .contains("object basket failed")
    );
    assert_eq!(
        error.object_context().unwrap().source.name(),
        b"TLorentzVector"
    );
    assert_eq!(error.read_context.as_ref().unwrap().entries, Some(4..8));
    assert_eq!(file.accounting().retained_bytes, baseline);
    let after_failure = reads.get();
    assert!(reader.try_next_batch().unwrap().is_none());
    drop(reader);
    drop(plan);
    drop(tree);
    drop(keys);
    drop(file);
    let value = first.row(2).unwrap().record(&field).unwrap();
    assert_eq!(
        value
            .f64(&value.field_named(b"fE").unwrap().unwrap())
            .unwrap(),
        12.5
    );
    assert_eq!(first.entry_range(), 0..4);
    assert_eq!(reads.get(), after_failure);
}
