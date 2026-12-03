use froot::io::MemorySource;
use froot::{DecoderRegistry, ReadOptions, RootFile, Shape};
const SPARSE: &[u8] = include_bytes!("fixtures/clones_sparse/sparse.root");

#[test]
fn sparse_standalone_retains_interior_and_explicit_trailing_slots() {
    let file = RootFile::from_source(
        MemorySource::new(SPARSE),
        ReadOptions::with_budget(500_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let plan = file
        .prepare_object(
            &keys.key_latest(b"p4s").unwrap().unwrap(),
            &DecoderRegistry::standard(),
        )
        .unwrap();
    let object = file.load_object(&plan).unwrap();
    let record = object.record();
    let elements = record.field_named(b"elements").unwrap().unwrap();
    assert_eq!(elements.element_shape(), Some(Shape::Optional));
    let slots = record.sequence(&elements).unwrap();
    assert_eq!(slots.len(), 8);
    assert_eq!(slots.source_class().unwrap().name(), b"TLorentzVector");
    assert_eq!(slots.source_class().unwrap().version(), 4);
    for slot in [1, 3, 4, 5, 6, 7] {
        assert!(slots.optional_row(slot).unwrap().is_none());
        assert!(slots.row(slot).is_err());
    }
    let value = slots.optional_row(2).unwrap().unwrap();
    let energy = value.field_named(b"fE").unwrap().unwrap();
    assert_eq!(value.f64(&energy).unwrap(), 312.25);
    assert!(slots.optional_row(8).is_err());
    drop(plan);
    drop(keys);
    drop(file);
    assert_eq!(value.f64(&energy).unwrap(), 312.25);
}

#[test]
fn sparse_events_preserve_slot_axes_validity_and_properties_without_prior_event_values() {
    let file = RootFile::from_source(
        MemorySource::new(SPARSE),
        ReadOptions::with_budget(700_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let extents = [0, 3, 4, 8, 4, 5, 2, 6, 0];
    let occupied: [&[usize]; 9] = [
        &[],
        &[0, 1, 2],
        &[0, 2],
        &[0, 2],
        &[1, 3],
        &[],
        &[0, 1],
        &[0],
        &[],
    ];
    for (name, p4) in [(b"p4s".as_slice(), true), (b"v3s", false)] {
        let plan = tree
            .prepare(&tree.schema().field_named(name).unwrap().unwrap())
            .unwrap();
        for cap in [1, 4, 9] {
            let mut reader = plan.reader(0..9, cap, 50_000).unwrap();
            let mut seen = 0;
            for result in reader.batches() {
                let batch = result.unwrap();
                let records = batch.column(plan.field()).unwrap().as_record().unwrap();
                let field = records.field_named(b"elements").unwrap().unwrap();
                let sequences = records.column(&field).unwrap().as_sequence().unwrap();
                let optional = sequences.optional_elements().unwrap();
                let values = optional.values();
                let coordinate = values
                    .field_named(if p4 { b"fE" } else { b"fX" })
                    .unwrap()
                    .unwrap();
                let bulk = values.column(&coordinate).unwrap().as_f64().unwrap();
                assert_eq!(optional.len(), *sequences.offsets().last().unwrap());
                assert_eq!(optional.validity().len(), bulk.len());
                let mut flat = 0;
                for row in 0..batch.len() {
                    let event = batch.entry_at(row).unwrap() as usize;
                    let slots = sequences.row(row).unwrap();
                    assert_eq!(slots.len(), extents[event]);
                    let record = records.row(row).unwrap();
                    assert_eq!(
                        record
                            .i32(&record.field_named(b"lower_bound").unwrap().unwrap())
                            .unwrap(),
                        -3
                    );
                    assert_eq!(
                        record
                            .bytes(&record.field_named(b"name").unwrap().unwrap())
                            .unwrap(),
                        if event % 2 == 1 {
                            b"sparse-\xff-name".as_slice()
                        } else {
                            b"sparse-even"
                        }
                    );
                    let base = record
                        .record(&record.field_named(b"TObject").unwrap().unwrap())
                        .unwrap();
                    assert_eq!(
                        base.u32(&base.field_named(b"fUniqueID").unwrap().unwrap())
                            .unwrap(),
                        70 + event as u32
                    );
                    assert_eq!(
                        base.u32(&base.field_named(b"fBits").unwrap().unwrap())
                            .unwrap(),
                        512
                    );
                    for index in 0..slots.len() {
                        let present = occupied[event].contains(&index);
                        assert_eq!(optional.validity()[flat], u8::from(present));
                        let value = slots.optional_row(index).unwrap();
                        assert_eq!(value.is_some(), present);
                        assert_eq!(optional.row(flat).unwrap().is_some(), present);
                        if let Some(value) = value {
                            let expected =
                                event as f64 * 100. + index as f64 + if p4 { 10.25 } else { 0.25 };
                            assert_eq!(value.f64(&coordinate).unwrap(), expected);
                            assert_eq!(bulk[flat], expected);
                            let base = value
                                .record(&value.field_named(b"TObject").unwrap().unwrap())
                                .unwrap();
                            assert_eq!(
                                base.u32(&base.field_named(b"fUniqueID").unwrap().unwrap())
                                    .unwrap(),
                                event as u32 * 1000 + index as u32
                            );
                        } else {
                            assert!(values.row(flat).is_err());
                        }
                        flat += 1;
                    }
                    seen += 1;
                }
                assert!(optional.row(optional.len()).is_err());
            }
            assert_eq!(seen, 9);
        }
    }
    for (name, extent) in [(b"holes".as_slice(), 5), (b"empty", 0), (b"dense", 3)] {
        let plan = file
            .prepare_object(
                &keys.key_latest(name).unwrap().unwrap(),
                &DecoderRegistry::standard(),
            )
            .unwrap();
        let value = file.load_object(&plan).unwrap();
        let record = value.record();
        let slots = record
            .sequence(&record.field_named(b"elements").unwrap().unwrap())
            .unwrap();
        assert_eq!(slots.len(), extent);
        for slot in 0..extent {
            assert_eq!(
                slots.optional_row(slot).unwrap().is_some(),
                name == b"dense"
            );
        }
    }
}

#[test]
fn invalid_slot_payloads_and_persistent_references_never_publish_partial_values() {
    use froot::ErrorKind;
    // Derived, independently checked mutation offsets are recorded in the manifest.
    for (offset, replacement, kind) in [
        (455, vec![2], ErrorKind::Malformed),
        (455, vec![1], ErrorKind::Unsupported),
        (403, vec![0, 0, 0, 16], ErrorKind::Unsupported),
    ] {
        let mut bytes = SPARSE.to_vec();
        bytes[offset..offset + replacement.len()].copy_from_slice(&replacement);
        let file = RootFile::from_source(
            MemorySource::new(bytes),
            ReadOptions::with_budget(500_000).unwrap(),
        )
        .unwrap();
        let keys = file.key_catalog();
        let plan = file
            .prepare_object(
                &keys.key_latest(b"p4s").unwrap().unwrap(),
                &DecoderRegistry::standard(),
            )
            .unwrap();
        let baseline = file.accounting().retained_bytes;
        let error = file.load_object(&plan).err().unwrap();
        assert_eq!(error.kind, kind, "offset {offset}: {error}");
        assert_eq!(
            error.object_context().unwrap().key_offset,
            Some(keys.key_latest(b"p4s").unwrap().unwrap().offset())
        );
        if offset == 403 {
            assert_eq!(error.element_index(), Some(0));
        } else {
            assert_eq!(error.element_index(), Some(1));
        }
        assert_eq!(file.accounting().retained_bytes, baseline);
        let valid = file
            .prepare_object(
                &keys.key_latest(b"v3s").unwrap().unwrap(),
                &DecoderRegistry::standard(),
            )
            .unwrap();
        assert!(file.load_object(&valid).is_ok());
    }
}

#[test]
fn a_late_bad_slot_keeps_retained_sparse_batches_and_reports_the_failed_event() {
    use froot::ErrorKind;
    let mut bytes = SPARSE.to_vec();
    bytes[3772] = 2; // Event 7, first slot: manifest-traced.
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(700_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let plan = tree
        .prepare(&tree.schema().field_named(b"p4s").unwrap().unwrap())
        .unwrap();
    let mut reader = plan.reader(0..9, 3, 50_000).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    let second = reader.try_next_batch().unwrap().unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Malformed);
    assert_eq!(error.element_index(), Some(0));
    assert_eq!(error.read_context.as_ref().unwrap().entries, Some(7..8));
    assert!(reader.try_next_batch().unwrap().is_none());
    let records = second.column(plan.field()).unwrap().as_record().unwrap();
    let field = records.field_named(b"elements").unwrap().unwrap();
    let sequences = records.column(&field).unwrap().as_sequence().unwrap();
    let optional = sequences.optional_elements().unwrap();
    assert_eq!(
        optional.validity(),
        &[1, 0, 1, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0]
    );
    let value = sequences.row(0).unwrap().optional_row(2).unwrap().unwrap();
    let energy = value.field_named(b"fE").unwrap().unwrap();
    drop(reader);
    drop(plan);
    drop(tree);
    drop(keys);
    drop(file);
    assert_eq!(value.f64(&energy).unwrap(), 312.25);
    assert_eq!(first.entry_range(), 0..3);
}

#[test]
fn retained_optional_storage_is_charged_and_resource_refusal_can_be_retried() {
    use froot::ErrorKind;
    let file = RootFile::from_source(
        MemorySource::new(SPARSE),
        ReadOptions::with_budget(700_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"p4s").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..9, 3, 50_000).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    let clone = first.clone();
    let baseline = file.accounting().retained_bytes;
    drop(clone);
    assert_eq!(file.accounting().retained_bytes, baseline);
    let budget = file.memory_budget();
    budget.set_limit(baseline + 1).unwrap();
    assert_eq!(
        reader.try_next_batch().err().unwrap().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(file.accounting().retained_bytes, baseline);
    drop(first);
    assert!(file.accounting().retained_bytes < baseline);
    budget.set_limit(700_000).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 3..6);
    let records = batch.column(plan.field()).unwrap().as_record().unwrap();
    let own = records.field_named(b"elements").unwrap().unwrap();
    let foreign = tree
        .prepare(&field)
        .unwrap()
        .field()
        .children()
        .unwrap()
        .find(|f| f.name() == b"elements")
        .unwrap();
    assert_eq!(
        records
            .row(0)
            .unwrap()
            .sequence(&foreign)
            .err()
            .unwrap()
            .kind,
        ErrorKind::InvalidHandle
    );
    let slots = records.column(&own).unwrap().as_sequence().unwrap();
    assert!(slots.row(0).unwrap().optional_row(7).unwrap().is_none());
}

struct SlotCodec(u8);
impl froot::DecoderFactory for SlotCodec {
    fn prepare(
        &self,
        request: &froot::DecodeRequest<'_>,
    ) -> Result<froot::PreparedDecoder, froot::Error> {
        use froot::{FieldType, PrimitiveType, RecordField, Schema};
        let budget = request.memory_budget();
        let element = Schema::record(
            &budget,
            b"item",
            &[RecordField {
                name: b"id",
                value: FieldType::Primitive(PrimitiveType::I32),
            }],
        )?;
        let schema = Schema::record(
            &budget,
            b"external-slots",
            &[RecordField {
                name: b"slots",
                value: FieldType::SequenceOptional(&element),
            }],
        )?;
        request.finish(schema, froot::DecoderFraming::Counted, SlotCodec(self.0))
    }
}
impl froot::DecoderPlan for SlotCodec {
    fn decode(
        &self,
        input: &mut froot::DecodeContext<'_>,
        output: &mut froot::RecordBuilder<'_>,
    ) -> Result<(), froot::Error> {
        input.read_bytes(185)?; // Pinned p4s counted body (191 minus six framing bytes).
        let mut slots = output.sequence(b"slots", 2)?;
        match self.0 {
            0 => slots.absent(0)?, // Slot 1 is missing its disposition.
            1 => {
                slots.absent(0)?;
                slots.element(0)?;
            }
            2 => {
                slots.element(0)?.set(b"id", froot::ScalarValue::I32(42))?;
                slots.absent(0)?;
            }
            3 => {
                slots.absent(0)?;
                slots.element(1)?.set(b"id", froot::ScalarValue::I32(42))?;
            }
            4 => {
                slots.element(0)?;
                slots.absent(1)?;
            }
            _ => unreachable!(),
        }
        Ok(())
    }
}
#[test]
fn external_codecs_must_supply_each_optional_slot_once_and_supply_present_children() {
    let file = RootFile::from_source(
        MemorySource::new(SPARSE),
        ReadOptions::with_budget(500_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"p4s").unwrap().unwrap();
    for case in 0..5 {
        let mut registry = DecoderRegistry::standard();
        registry
            .register(
                b"TClonesArray",
                4,
                std::rc::Rc::new(SlotCodec(case)),
                froot::RegistrationPolicy::Replace,
            )
            .unwrap();
        let plan = file.prepare_object(&key, &registry).unwrap();
        let baseline = file.accounting().retained_bytes;
        if case == 3 {
            let object = file.load_object(&plan).unwrap();
            let record = object.record();
            let slots = record
                .sequence(&record.field_named(b"slots").unwrap().unwrap())
                .unwrap();
            assert!(slots.optional_row(0).unwrap().is_none());
            let value = slots.optional_row(1).unwrap().unwrap();
            assert_eq!(
                value
                    .i32(&value.field_named(b"id").unwrap().unwrap())
                    .unwrap(),
                42
            );
        } else {
            let error = file.load_object(&plan).err().unwrap();
            assert_eq!(error.kind, froot::ErrorKind::InvalidRequest);
        }
        assert_eq!(file.accounting().retained_bytes, baseline);
    }
}

#[test]
fn optional_bulk_records_cannot_silently_become_nonoptional_writer_input() {
    use froot::{EncodeTarget, EncoderRegistry, ErrorKind, FileWriter, WriteOptions, WriterState};
    let file = RootFile::from_source(
        MemorySource::new(SPARSE),
        ReadOptions::with_budget(700_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let plan = tree
        .prepare(&tree.schema().field_named(b"p4s").unwrap().unwrap())
        .unwrap();
    let batch = plan
        .reader(0..9, 9, 50_000)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let record = batch.column(plan.field()).unwrap().as_record().unwrap();
    let sequences = record
        .column(&record.field_named(b"elements").unwrap().unwrap())
        .unwrap()
        .as_sequence()
        .unwrap();
    let mut writer = FileWriter::new_record_tree(
        std::io::Cursor::new(Vec::new()),
        b"events",
        b"p4",
        EncodeTarget::objectwise(b"TLorentzVector", 4),
        &EncoderRegistry::standard(),
        WriteOptions::new(500_000, 7).unwrap(),
    )
    .map_err(|f| f.error)
    .unwrap();
    assert_eq!(
        writer
            .append_records(sequences.optional_elements().unwrap().values())
            .err()
            .unwrap()
            .kind,
        ErrorKind::InvalidRequest
    );
    assert_eq!(writer.state(), WriterState::Open);
    assert_eq!(writer.finish().map_err(|f| f.error).unwrap().entries, 0);
}
