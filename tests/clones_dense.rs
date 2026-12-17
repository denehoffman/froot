use froot::ErrorKind;
use froot::io::MemorySource;
use froot::{DecoderRegistry, ReadOptions, RootFile, Shape};
const DENSE: &[u8] = include_bytes!("fixtures/clones_dense/dense.root");

struct ReplacementClones(std::rc::Rc<std::cell::Cell<usize>>);
impl froot::DecoderFactory for ReplacementClones {
    fn prepare(
        &self,
        request: &froot::DecodeRequest<'_>,
    ) -> Result<froot::PreparedDecoder, froot::Error> {
        self.0.set(self.0.get() + 1);
        Err(request.error(ErrorKind::Configuration, "replacement decoder selected"))
    }
}

#[test]
fn explicit_collection_replacements_run_before_builtin_header_requirements() {
    let mut bytes = DENSE.to_vec();
    // Manifest-traced bypass bits in the standalone and first event headers.
    for offset in [343, 1024] {
        bytes[offset..offset + 4].copy_from_slice(&[0, 0, 0x11, 0]);
    }
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(600_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"p4s").unwrap().unwrap();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"p4s").unwrap().unwrap();
    let default = file
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    assert_eq!(
        file.load_object(&default).err().unwrap().kind,
        ErrorKind::Unsupported
    );
    let default = tree.prepare(&field).unwrap();
    let mut reader = default.reader(0..3, 3, 50_000).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.read_context.unwrap().entries, Some(1..2));
    let seen = std::rc::Rc::new(std::cell::Cell::new(0));
    let mut registry = DecoderRegistry::standard();
    registry
        .register(
            b"TClonesArray",
            4,
            std::rc::Rc::new(ReplacementClones(seen.clone())),
            froot::RegistrationPolicy::Replace,
        )
        .unwrap();
    assert_eq!(
        file.prepare_object(&key, &registry).err().unwrap().kind,
        ErrorKind::Configuration
    );
    assert_eq!(
        tree.prepare_with_registry(&field, &registry)
            .err()
            .unwrap()
            .kind,
        ErrorKind::Configuration
    );
    assert_eq!(seen.get(), 2);
}

#[test]
fn standalone_dense_clones_use_retained_general_sequences_and_record_properties() {
    let file = RootFile::from_source(
        MemorySource::new(DENSE),
        ReadOptions::with_budget(400_000).unwrap(),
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
    assert_eq!(elements.shape(), Some(Shape::Sequence));
    let values = record.sequence(&elements).unwrap();
    assert!(record.record(&elements).is_err());
    assert_eq!(values.len(), 4);
    assert_eq!(values.source_class().unwrap().name(), b"TLorentzVector");
    assert_eq!(values.source_class().unwrap().version(), 4);
    assert_eq!(
        record
            .bytes(&record.field_named(b"name").unwrap().unwrap())
            .unwrap(),
        b"dense-\xff-name"
    );
    assert_eq!(
        record
            .i32(&record.field_named(b"lower_bound").unwrap().unwrap())
            .unwrap(),
        -3
    );
    let row = values.row(2).unwrap();
    let energy = row.field_named(b"fE").unwrap().unwrap();
    assert_eq!(row.f64(&energy).unwrap(), 112.25);
    drop(plan);
    drop(keys);
    drop(file);
    assert_eq!(row.f64(&energy).unwrap(), 112.25);
}

#[test]
fn dense_event_sequences_preserve_changing_lengths_order_properties_and_bulk_columns() {
    let file = RootFile::from_source(
        MemorySource::new(DENSE),
        ReadOptions::with_budget(600_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let lengths = [0usize, 3, 1, 5, 0, 2, 4, 1, 0];
    for (name, class) in [
        (b"p4s".as_slice(), b"TLorentzVector".as_slice()),
        (b"v3s", b"TVector3"),
    ] {
        let plan = tree
            .prepare(&tree.schema().field_named(name).unwrap().unwrap())
            .unwrap();
        for cap in [1, 4, 9] {
            let mut reader = plan.reader(0..9, cap, 50_000).unwrap();
            let mut seen = 0;
            for result in reader.batches() {
                let batch = result.unwrap();
                let record = batch.column(plan.field()).unwrap().as_record().unwrap();
                let elements = record.field_named(b"elements").unwrap().unwrap();
                let sequences = record.column(&elements).unwrap().as_sequence().unwrap();
                assert_eq!(sequences.source_class().unwrap().name(), class);
                assert_eq!(sequences.offsets()[0], 0);
                let flat = sequences.elements();
                let coordinate = flat
                    .field_named(if class == b"TLorentzVector" {
                        b"fE"
                    } else {
                        b"fX"
                    })
                    .unwrap()
                    .unwrap();
                let values = flat.column(&coordinate).unwrap().as_f64().unwrap();
                assert_eq!(values.len(), *sequences.offsets().last().unwrap());
                let names = record
                    .column(&record.field_named(b"name").unwrap().unwrap())
                    .unwrap()
                    .as_bytes()
                    .unwrap();
                let mut at = 0;
                for row in 0..batch.len() {
                    let entry = batch.entry_at(row).unwrap() as usize;
                    let items = sequences.row(row).unwrap();
                    assert_eq!(items.len(), lengths[entry]);
                    let dynamic = record.row(row).unwrap();
                    assert_eq!(
                        dynamic
                            .i32(&record.field_named(b"lower_bound").unwrap().unwrap())
                            .unwrap(),
                        -3
                    );
                    assert_eq!(
                        names.row(row).unwrap(),
                        if entry % 2 == 1 {
                            b"dense-\xff-name".as_slice()
                        } else {
                            b"empty-dense"
                        }
                    );
                    let base = dynamic
                        .record(&record.field_named(b"TObject").unwrap().unwrap())
                        .unwrap();
                    assert_eq!(
                        base.u32(&base.field_named(b"fUniqueID").unwrap().unwrap())
                            .unwrap(),
                        50 + entry as u32
                    );
                    assert_eq!(
                        base.u32(&base.field_named(b"fBits").unwrap().unwrap())
                            .unwrap(),
                        256
                    );
                    for j in 0..items.len() {
                        let value = items.row(j).unwrap();
                        let x = entry as f64 * 100. + j as f64 + 0.25;
                        let expected = if class == b"TLorentzVector" {
                            x + 10.
                        } else {
                            x
                        };
                        assert_eq!(value.f64(&coordinate).unwrap(), expected);
                        assert_eq!(values[at], expected);
                        at += 1;
                    }
                    assert!(items.row(items.len()).is_err());
                    seen += 1;
                }
            }
            assert_eq!(seen, 9);
        }
    }
}

#[test]
fn unsupported_or_malformed_collection_bytes_never_publish_partial_objects() {
    // Exact pinned producer offsets and mutations are recorded in manifest.json.
    for (offset, replacement, kind, element) in [
        (343, vec![0, 0, 0x11, 0], ErrorKind::Unsupported, None),
        (385, vec![0], ErrorKind::Malformed, Some(1)),
        (385, vec![2], ErrorKind::Malformed, Some(0)),
        (
            377,
            vec![0x7f, 0xff, 0xff, 0xff],
            ErrorKind::Malformed,
            None,
        ),
        (376, vec![b'5'], ErrorKind::Unsupported, None),
        (406, vec![0, 2], ErrorKind::Unsupported, Some(0)),
    ] {
        let mut bytes = DENSE.to_vec();
        bytes[offset..offset + replacement.len()].copy_from_slice(&replacement);
        let file = RootFile::from_source(
            MemorySource::new(bytes),
            ReadOptions::with_budget(400_000).unwrap(),
        )
        .unwrap();
        let keys = file.key_catalog();
        let key = keys.key_latest(b"p4s").unwrap().unwrap();
        let error = match file.prepare_object(&key, &DecoderRegistry::standard()) {
            Ok(plan) => file.load_object(&plan).err().unwrap(),
            Err(error) => error,
        };
        assert_eq!(error.kind, kind, "offset {offset}: {error}");
        assert_eq!(error.element_index(), element);
        assert_eq!(
            error.object_context().unwrap().key_offset,
            Some(key.offset())
        );
        let plan = file
            .prepare_object(
                &keys.key_latest(b"v3s").unwrap().unwrap(),
                &DecoderRegistry::standard(),
            )
            .unwrap();
        assert!(file.load_object(&plan).is_ok());
    }
}

#[test]
fn a_failed_later_sequence_keeps_published_batches_and_reports_the_exact_entry() {
    let mut bytes = DENSE.to_vec();
    bytes[3373] = 0; // Event 6's first slot, manifest-traced.
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(600_000).unwrap(),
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
    assert_eq!(error.read_context.as_ref().unwrap().entries, Some(6..7));
    assert!(reader.try_next_batch().unwrap().is_none());
    let record = second.column(plan.field()).unwrap().as_record().unwrap();
    let field = record.field_named(b"elements").unwrap().unwrap();
    let values = record.column(&field).unwrap().as_sequence().unwrap();
    assert_eq!(values.row(0).unwrap().len(), 5);
    assert!(values.row(1).unwrap().is_empty());
    let row = values.row(2).unwrap().row(1).unwrap();
    let energy = row.field_named(b"fE").unwrap().unwrap();
    drop(reader);
    drop(plan);
    drop(tree);
    drop(keys);
    drop(file);
    assert_eq!(row.f64(&energy).unwrap(), 511.25);
    assert_eq!(first.entry_range(), 0..3);
}

#[test]
fn sequence_pressure_is_retryable_and_foreign_handles_cannot_address_elements() {
    let file = RootFile::from_source(
        MemorySource::new(DENSE),
        ReadOptions::with_budget(600_000).unwrap(),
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
    let budget = file.memory_budget();
    let baseline = budget.snapshot().retained_bytes;
    budget.set_limit(baseline + 1).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(budget.snapshot().retained_bytes, baseline);
    drop(first);
    budget.set_limit(600_000).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 3..6);
    let record = batch.column(plan.field()).unwrap().as_record().unwrap();
    let sequence = record.field_named(b"elements").unwrap().unwrap();
    let values = record.column(&sequence).unwrap().as_sequence().unwrap();
    let independent = tree.prepare(&field).unwrap();
    let foreign = independent
        .field()
        .children()
        .unwrap()
        .find(|field| field.name() == b"elements")
        .unwrap();
    assert_eq!(
        record
            .row(0)
            .unwrap()
            .sequence(&foreign)
            .err()
            .unwrap()
            .kind,
        ErrorKind::InvalidHandle
    );
    let element = values.row(0).unwrap().row(0).unwrap();
    let energy = element.field_named(b"fE").unwrap().unwrap();
    assert_eq!(
        record.row(0).unwrap().f64(&energy).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    assert_eq!(element.f64(&energy).unwrap(), 310.25);
}

struct MissingVector(std::rc::Rc<std::cell::Cell<usize>>);
struct MissingPlan {
    base: froot::PreparedDecoder,
    seen: std::rc::Rc<std::cell::Cell<usize>>,
}
impl froot::DecoderFactory for MissingVector {
    fn prepare(
        &self,
        request: &froot::DecodeRequest<'_>,
    ) -> Result<froot::PreparedDecoder, froot::Error> {
        use froot::{FieldType, PrimitiveType, RecordField, Schema};
        let base = request.prepare_child(b"TObject", Some(1))?;
        let schema = Schema::record(
            &request.memory_budget(),
            b"external-vector",
            &[
                RecordField {
                    name: b"TObject",
                    value: FieldType::Record(base.schema()),
                },
                RecordField {
                    name: b"fX",
                    value: FieldType::Primitive(PrimitiveType::F64),
                },
                RecordField {
                    name: b"fY",
                    value: FieldType::Primitive(PrimitiveType::F64),
                },
                RecordField {
                    name: b"fZ",
                    value: FieldType::Primitive(PrimitiveType::F64),
                },
            ],
        )?;
        request.finish(
            schema,
            froot::DecoderFraming::Counted,
            MissingPlan {
                base,
                seen: self.0.clone(),
            },
        )
    }
}
impl froot::DecoderPlan for MissingPlan {
    fn decode(
        &self,
        input: &mut froot::DecodeContext<'_>,
        output: &mut froot::RecordBuilder<'_>,
    ) -> Result<(), froot::Error> {
        self.seen.set(self.seen.get() + 1);
        input.decode_child(&self.base, b"TObject", output)?;
        output.set(b"fX", froot::ScalarValue::F64(input.read_f64()?))?;
        output.set(b"fY", froot::ScalarValue::F64(input.read_f64()?))?;
        input.read_f64()?; // A faulty external decoder consumes fZ without supplying it.
        Ok(())
    }
}
#[test]
fn external_contained_decoder_output_is_checked_before_the_next_element() {
    let file = RootFile::from_source(
        MemorySource::new(DENSE),
        ReadOptions::with_budget(500_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"v3s").unwrap().unwrap();
    let valid = file
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let mut registry = DecoderRegistry::standard();
    let seen = std::rc::Rc::new(std::cell::Cell::new(0));
    registry
        .register(
            b"TVector3",
            3,
            std::rc::Rc::new(MissingVector(seen.clone())),
            froot::RegistrationPolicy::Replace,
        )
        .unwrap();
    let plan = file.prepare_object(&key, &registry).unwrap();
    let baseline = file.accounting().retained_bytes;
    let error = file.load_object(&plan).err().unwrap();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    assert_eq!(error.element_index(), Some(0));
    assert_eq!(error.object_context().unwrap().source.name(), b"TVector3");
    assert_eq!(seen.get(), 1);
    assert_eq!(file.accounting().retained_bytes, baseline);
    assert!(file.load_object(&valid).is_ok());
}

struct CaughtRefusal(bool);
struct CaughtRefusalPlan {
    bytes: bool,
    budget: froot::MemoryBudget,
}
impl froot::DecoderFactory for CaughtRefusal {
    fn prepare(
        &self,
        request: &froot::DecodeRequest<'_>,
    ) -> Result<froot::PreparedDecoder, froot::Error> {
        use froot::{FieldType, PrimitiveType, RecordField, Schema};
        let budget = request.memory_budget();
        let element = Schema::record(
            &budget,
            b"element",
            &[RecordField {
                name: b"value",
                value: FieldType::Primitive(PrimitiveType::I32),
            }],
        )?;
        let schema = Schema::record(
            &budget,
            b"caught-refusal",
            &[RecordField {
                name: b"payload",
                value: if self.0 {
                    FieldType::Bytes
                } else {
                    FieldType::Sequence(&element)
                },
            }],
        )?;
        request.finish(
            schema,
            froot::DecoderFraming::Counted,
            CaughtRefusalPlan {
                bytes: self.0,
                budget,
            },
        )
    }
}
impl froot::DecoderPlan for CaughtRefusalPlan {
    fn decode(
        &self,
        input: &mut froot::DecodeContext<'_>,
        output: &mut froot::RecordBuilder<'_>,
    ) -> Result<(), froot::Error> {
        // The pinned standalone p4s body is 314 bytes, including six framing bytes.
        input.read_bytes(308)?;
        let accounting = self.budget.snapshot();
        self.budget.set_limit(accounting.retained_bytes)?;
        let refusal = if self.bytes {
            output.set_bytes(b"payload", b"x").err()
        } else {
            output.sequence(b"payload", 1).err()
        };
        self.budget.set_limit(accounting.limit_bytes)?;
        assert_eq!(refusal.unwrap().kind, ErrorKind::ResourceLimit);
        Ok(()) // Catching a failed builder call must not count as supplying a value.
    }
}
#[test]
fn caught_variable_builder_refusals_leave_required_values_missing() {
    let file = RootFile::from_source(
        MemorySource::new(DENSE),
        ReadOptions::with_budget(500_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"p4s").unwrap().unwrap();
    for bytes in [true, false] {
        let mut registry = DecoderRegistry::standard();
        registry
            .register(
                b"TClonesArray",
                4,
                std::rc::Rc::new(CaughtRefusal(bytes)),
                froot::RegistrationPolicy::Replace,
            )
            .unwrap();
        let plan = file.prepare_object(&key, &registry).unwrap();
        let baseline = file.accounting().retained_bytes;
        let error = file.load_object(&plan).err().unwrap();
        assert_eq!(error.kind, ErrorKind::InvalidRequest);
        assert_eq!(file.accounting().retained_bytes, baseline);
    }
}

#[test]
fn selected_four_vectors_skip_a_bad_entry_in_the_same_basket() {
    let mut bytes = DENSE.to_vec();
    bytes[3373] = 0; // Inconsistent presence flag at entry 6, before entry 7 in this basket.
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(600_000).unwrap(),
    )
    .unwrap();
    let tree = file.tree("events").unwrap();
    let selected = tree.select(["p4s"]).unwrap();
    let batch = selected
        .batches_for(&[1, 2, 4, 7])
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let record = batch.branch_column("p4s").unwrap().as_record().unwrap();
    let elements = record.field_named(b"elements").unwrap().unwrap();
    let vectors = record.column(&elements).unwrap().as_sequence().unwrap();
    assert_eq!(vectors.offsets(), [0, 3, 4, 4, 5]);
    // The storage grew past five rows. Spare capacity is never published.
    assert_eq!(vectors.optional_elements().unwrap().validity(), &[1; 5]);
    assert_eq!(vectors.elements().len(), 5);
    let last = vectors.row(3).unwrap().row(0).unwrap();
    assert_eq!(last.get::<f64>("fE").unwrap(), 710.25);
    let mut invalid = selected.batches_for(&[1, 6, 7]).unwrap();
    let err = invalid.next().unwrap().err().unwrap();
    assert_eq!(err.kind, ErrorKind::Malformed);
    assert_eq!(err.read_context.unwrap().entries, Some(6..7));
    assert!(invalid.next().is_none());
}
