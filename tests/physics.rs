use froot::io::MemorySource;
use froot::{
    DecodeContext, DecodeRequest, DecoderFactory, DecoderFraming, DecoderPlan, Error, ErrorKind,
    FieldType, PreparedDecoder, PrimitiveType, RecordBuilder, RecordField, RegistrationPolicy,
    ScalarValue, Schema,
};
use froot::{DecoderRegistry, ReadOptions, RootFile};
use std::{cell::Cell, rc::Rc};

const PHYSICS: &[u8] = include_bytes!("fixtures/physics/physics.root");

#[test]
fn load_a_retained_record_with_nested_physics_values_and_source_identity() {
    let file = RootFile::from_source(
        MemorySource::new(PHYSICS),
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    let key = file.key_catalog();
    let key = key.key_latest(b"p4").unwrap().unwrap();
    let plan = file
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    assert_eq!(
        plan.interpretation(),
        froot::DecoderInterpretation::Registered
    );
    assert_eq!(plan.source_class().name(), b"TLorentzVector");
    assert_eq!(plan.source_class().version(), 4);
    assert_eq!(plan.source_class().checksum(), Some(0xe3dec1a1));
    let energy = plan.schema().field_named(b"fE").unwrap().unwrap();
    let momentum = plan.schema().field_named(b"fP").unwrap().unwrap();
    let object = file.load_object(&plan).unwrap();
    drop(plan);
    drop(file);
    let record = object.record();
    assert_eq!(record.f64(&energy).unwrap(), 10.5);
    let p = record.record(&momentum).unwrap();
    let x = p.field_named(b"fX").unwrap().unwrap();
    assert_eq!(p.f64(&x).unwrap(), 1.25);
}

#[test]
fn source_catalog_preserves_qualified_bases_and_members_separately_from_logical_values() {
    let file = RootFile::from_source(
        MemorySource::new(PHYSICS),
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"v3").unwrap().unwrap();
    let plan = file
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let class = plan.source_class();
    assert_eq!((class.version(), class.checksum()), (3, Some(0xabb6be1e)));
    let members: Vec<_> = class.members().collect();
    assert_eq!(members.len(), 4);
    assert_eq!(members[0].declaring_class, b"TVector3");
    assert_eq!(members[0].base_version, Some(1));
    assert_eq!(members[0].base_checksum, Some(0x901bc02d));
    assert_eq!(members[1].name, b"fX");
    assert_eq!(members[1].type_name, b"double");
    assert_eq!(members[1].max_index, [0; 5]);
    let base = plan.catalog().resolve(b"TObject", Some(1)).unwrap();
    assert_eq!(base.basis(), froot::SourceBasis::KnownBase);
    assert_eq!(base.checksum(), Some(0x901bc02d));
    assert_eq!(plan.catalog().classes().count(), 2); // No invented on-file TObject record.
    let object = file.load_object(&plan).unwrap();
    let record = object.record();
    let x = record.field_named(b"fX").unwrap().unwrap();
    assert_eq!(record.f64(&x).unwrap().to_bits(), (-0.0f64).to_bits());
    let base = record
        .record(&record.field_named(b"TObject").unwrap().unwrap())
        .unwrap();
    assert_eq!(
        base.u32(&base.field_named(b"fUniqueID").unwrap().unwrap())
            .unwrap(),
        23
    );
    assert_eq!(
        base.u32(&base.field_named(b"fBits").unwrap().unwrap())
            .unwrap(),
        0
    );
    assert_eq!(
        record
            .f64(&base.field_named(b"fUniqueID").unwrap().unwrap())
            .unwrap_err()
            .kind,
        froot::ErrorKind::InvalidHandle
    );
}

// An external consumer supplies a real codec using only public support types.
struct VectorFactory {
    workspace: usize,
    calls: Rc<Cell<usize>>,
}
struct VectorPlan {
    base: PreparedDecoder,
    workspace: usize,
    calls: Rc<Cell<usize>>,
}
impl DecoderFactory for VectorFactory {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        assert_eq!(
            (request.source().name(), request.source().version()),
            (b"TVector3".as_slice(), 3)
        );
        let base = request.prepare_child(b"TObject", Some(1))?;
        let schema = Schema::record(
            &request.memory_budget(),
            b"application-vector",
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
            DecoderFraming::Counted,
            VectorPlan {
                base,
                workspace: self.workspace,
                calls: self.calls.clone(),
            },
        )
    }
}
impl DecoderPlan for VectorPlan {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        self.calls.set(self.calls.get() + 1);
        input.decode_child(&self.base, b"TObject", output)?;
        let _workspace = input.workspace(self.workspace)?;
        for field in [b"fX", b"fY", b"fZ"] {
            output.set(field, ScalarValue::F64(input.read_f64()?))?;
        }
        Ok(())
    }
}

#[test]
fn external_nested_decoders_are_frozen_and_workspace_refusal_publishes_no_partial_value() {
    let file = RootFile::from_source(
        MemorySource::new(PHYSICS),
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"p4").unwrap().unwrap();
    let mut registry = froot::DecoderRegistry::standard();
    let old = file.prepare_object(&key, &registry).unwrap();
    let calls = Rc::new(Cell::new(0));
    assert_eq!(
        registry
            .register(
                b"TVector3",
                3,
                Rc::new(VectorFactory {
                    workspace: 4096,
                    calls: calls.clone()
                }),
                RegistrationPolicy::RejectConflict
            )
            .unwrap_err()
            .kind,
        ErrorKind::Configuration
    );
    registry
        .register(
            b"TVector3",
            3,
            Rc::new(VectorFactory {
                workspace: 4096,
                calls: calls.clone(),
            }),
            RegistrationPolicy::Replace,
        )
        .unwrap();
    let new = file.prepare_object(&key, &registry).unwrap();
    drop(registry);
    let budget = file.memory_budget();
    let retained = budget.snapshot().retained_bytes;
    budget.set_limit(retained + 1500).unwrap();
    let previous = file.load_object(&old).unwrap();
    assert_eq!(calls.get(), 0);
    drop(previous);
    let error = file.load_object(&new).err().unwrap();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(error.context, "decoder workspace");
    assert_eq!(calls.get(), 1);
    assert_eq!(budget.snapshot().retained_bytes, retained);
    let context = error.object_context().unwrap();
    assert_eq!(context.source.name(), b"TVector3");
    assert_eq!(context.source.version, Some(3));
    assert_eq!(context.key_offset, Some(key.offset()));
    budget.set_limit(100_000).unwrap();
    let value = file.load_object(&new).unwrap();
    assert_eq!(calls.get(), 2);
    assert_eq!(
        value
            .record()
            .f64(&value.record().field_named(b"fE").unwrap().unwrap())
            .unwrap(),
        10.5
    );
}

#[test]
fn exact_physics_version_still_requires_its_dictionary_checksum() -> Result<(), Error> {
    let mut bytes = PHYSICS.to_vec();
    let checksum = 0xe3dec1a1_u32.to_be_bytes();
    let index = bytes
        .windows(checksum.len())
        .position(|b| b == checksum)
        .unwrap();
    bytes[index] ^= 1;
    let file = RootFile::from_source(MemorySource::new(bytes), ReadOptions::with_budget(100_000)?)?;
    let error = file.record("p4").err().unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    let class = &error.object_context().unwrap().source;
    assert_eq!(class.name(), b"TLorentzVector");
    assert_eq!(class.version, Some(4));
    assert_eq!(class.checksum, Some(0xe2dec1a1));
    assert_eq!(file.record("v3")?.source_class().version(), 3);
    Ok(())
}

#[test]
fn producer_framing_mutations_fail_with_object_and_independent_nested_version_context() {
    // Offsets are the documented producer representation, applied through the
    // public byte-source seam, never a private parser or synthetic value format.
    for (relative, replacement, kind, nested) in [
        (0, vec![0x40, 0, 0, 0x7f], ErrorKind::Malformed, false),
        (4, vec![0, 5], ErrorKind::Unsupported, false),
        (16, vec![0x40, 0, 0, 0x25], ErrorKind::Malformed, true),
        (20, vec![0, 2], ErrorKind::Unsupported, true),
        (22, vec![0, 2], ErrorKind::Unsupported, false),
        (12, vec![0, 0, 0, 16], ErrorKind::Unsupported, false),
    ] {
        let mut bytes = PHYSICS.to_vec();
        // Physics fixture manifest records the p4 key at 272, header length 80.
        bytes[352 + relative..352 + relative + replacement.len()].copy_from_slice(&replacement);
        let file = RootFile::from_source(
            MemorySource::new(bytes),
            ReadOptions::with_budget(100_000).unwrap(),
        )
        .unwrap();
        let keys = file.key_catalog();
        let key = keys.key_latest(b"p4").unwrap().unwrap();
        let error = match file.prepare_object(&key, &DecoderRegistry::standard()) {
            Ok(plan) => file.load_object(&plan).err().unwrap(),
            Err(error) => error,
        };
        assert_eq!(error.kind, kind, "mutation {relative}: {error}");
        let context = error.object_context().unwrap();
        assert_eq!(context.key_offset, Some(key.offset()));
        if nested {
            assert_eq!(context.source.name(), b"TVector3");
        }
        if relative == 20 {
            assert_eq!(context.observed_version, Some(2));
        }
        // Independent valid content remains usable after failure.
        let key = keys.key_latest(b"v3").unwrap().unwrap();
        let plan = file
            .prepare_object(&key, &DecoderRegistry::standard())
            .unwrap();
        assert!(file.load_object(&plan).is_ok());
    }
}

struct ReuseFactory(PreparedDecoder);
impl DecoderFactory for ReuseFactory {
    fn prepare(&self, _: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        Ok(self.0.clone())
    }
}
// Captures a legitimately prepared child, without needing private plan access.
struct CaptureFactory {
    captured: Rc<std::cell::RefCell<Option<PreparedDecoder>>>,
}
impl DecoderFactory for CaptureFactory {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        let base = request.prepare_child(b"TObject", Some(1))?;
        *self.captured.borrow_mut() = Some(base);
        VectorFactory {
            workspace: 0,
            calls: Rc::new(Cell::new(0)),
        }
        .prepare(request)
    }
}
#[test]
fn a_factory_cannot_substitute_a_plan_for_another_source_representation() {
    let file = RootFile::from_source(
        MemorySource::new(PHYSICS),
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"v3").unwrap().unwrap();
    let captured = Rc::new(std::cell::RefCell::new(None));
    let mut registry = DecoderRegistry::standard();
    registry
        .register(
            b"TVector3",
            3,
            Rc::new(CaptureFactory {
                captured: captured.clone(),
            }),
            RegistrationPolicy::Replace,
        )
        .unwrap();
    let plan = file.prepare_object(&key, &registry).unwrap();
    let base = captured.borrow_mut().take().unwrap();
    registry
        .register(
            b"TVector3",
            3,
            Rc::new(ReuseFactory(base)),
            RegistrationPolicy::Replace,
        )
        .unwrap();
    let error = file
        .prepare_object(&key, &registry)
        .err()
        .expect("a TObject decoder cannot stand in for TVector3");
    assert_eq!(error.kind, ErrorKind::InvalidHandle);
    assert!(file.load_object(&plan).is_ok());
}

struct ControlledSource {
    reads: Rc<Cell<usize>>,
    fail: Rc<Cell<bool>>,
}
impl froot::io::ByteSource for ControlledSource {
    fn len(&self) -> u64 {
        PHYSICS.len() as u64
    }
    fn read_exact_at(&self, offset: u64, destination: &mut [u8]) -> std::io::Result<()> {
        self.reads.set(self.reads.get() + 1);
        if self.fail.get() {
            return Err(std::io::Error::other("physics source failed"));
        }
        froot::io::ByteSource::read_exact_at(&MemorySource::new(PHYSICS), offset, destination)
    }
}
struct FourVectorMapping {
    momentum: froot::FieldHandle,
    energy: froot::FieldHandle,
}
struct FourVectorView<'a> {
    momentum: froot::RecordView<'a>,
    energy: f64,
}
impl froot::ValueMapping for FourVectorMapping {
    type View<'a> = FourVectorView<'a>;
    fn view<'a>(&self, value: froot::RecordView<'a>) -> Result<Self::View<'a>, Error> {
        Ok(FourVectorView {
            momentum: value.record(&self.momentum)?,
            energy: value.f64(&self.energy)?,
        })
    }
}
#[test]
fn retained_records_and_manual_rust_views_do_no_io_and_share_one_owner_charge() {
    use froot::ValueMapping;
    let reads = Rc::new(Cell::new(0));
    let fail = Rc::new(Cell::new(false));
    let file = RootFile::from_source(
        ControlledSource {
            reads: reads.clone(),
            fail: fail.clone(),
        },
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let plan = file
        .prepare_object(
            &keys.key_latest(b"p4").unwrap().unwrap(),
            &DecoderRegistry::standard(),
        )
        .unwrap();
    let object = file.load_object(&plan).unwrap();
    let budget = file.memory_budget();
    let before = budget.snapshot().retained_bytes;
    let clone = object.clone();
    assert_eq!(budget.snapshot().retained_bytes, before);
    let mapped = {
        let binding = FourVectorMapping {
            momentum: plan.schema().field_named(b"fP").unwrap().unwrap(),
            energy: plan.schema().field_named(b"fE").unwrap().unwrap(),
        };
        binding.view(object.record()).unwrap()
    };
    let at_reads = reads.get();
    fail.set(true);
    let error = file.load_object(&plan).err().unwrap();
    assert_eq!(error.kind, ErrorKind::Io);
    assert!(
        std::error::Error::source(&error)
            .unwrap()
            .to_string()
            .contains("physics source failed")
    );
    assert_eq!(budget.snapshot().retained_bytes, before);
    drop(plan);
    drop(keys);
    drop(file);
    budget.set_limit(1).unwrap();
    let after_failure = reads.get();
    assert!(after_failure > at_reads);
    assert_eq!(mapped.energy, 10.5);
    assert_eq!(
        mapped
            .momentum
            .f64(&mapped.momentum.field_named(b"fY").unwrap().unwrap())
            .unwrap(),
        -2.5
    );
    let record = clone.record();
    assert_eq!(
        record
            .f64(&record.field_named(b"fE").unwrap().unwrap())
            .unwrap(),
        10.5
    );
    assert_eq!(reads.get(), after_failure);
    let retained = budget.snapshot().retained_bytes;
    drop(clone);
    assert_eq!(budget.snapshot().retained_bytes, retained);
    drop(object);
    assert!(budget.snapshot().retained_bytes < retained);
}

#[test]
fn preparation_and_load_pressure_are_recoverable_and_foreign_owner_plans_are_rejected() {
    let file = RootFile::from_source(
        MemorySource::new(PHYSICS),
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"p4").unwrap().unwrap();
    let budget = file.memory_budget();
    let baseline = budget.snapshot().retained_bytes;
    budget.set_limit(baseline + 1).unwrap();
    assert_eq!(
        file.prepare_object(&key, &DecoderRegistry::standard())
            .err()
            .unwrap()
            .kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(budget.snapshot().retained_bytes, baseline);
    budget.set_limit(100_000).unwrap();
    let plan = file
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let prepared = budget.snapshot().retained_bytes;
    budget.set_limit(prepared + 1).unwrap();
    assert_eq!(
        file.load_object(&plan).err().unwrap().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(budget.snapshot().retained_bytes, prepared);
    budget.set_limit(100_000).unwrap();
    let object = file.load_object(&plan).unwrap();
    let other = RootFile::from_source(
        MemorySource::new(PHYSICS),
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    assert_eq!(
        other.load_object(&plan).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    let other_keys = other.key_catalog();
    let other_plan = other
        .prepare_object(
            &other_keys.key_latest(b"p4").unwrap().unwrap(),
            &DecoderRegistry::standard(),
        )
        .unwrap();
    let foreign = other_plan.schema().field_named(b"fE").unwrap().unwrap();
    assert_eq!(
        object.record().f64(&foreign).unwrap_err().kind,
        ErrorKind::InvalidHandle
    );
}

#[derive(Clone, Copy)]
enum BadOutput {
    Missing,
    Duplicate,
    WrongType,
    UnknownField,
    UnconsumedBytes,
}
struct BadFactory(BadOutput);
impl DecoderFactory for BadFactory {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        let schema = Schema::record(
            &request.memory_budget(),
            b"test-output",
            &[RecordField {
                name: b"x",
                value: FieldType::Primitive(PrimitiveType::F64),
            }],
        )?;
        request.finish(schema, DecoderFraming::Counted, BadFactory(self.0))
    }
}
impl DecoderPlan for BadFactory {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        input.read_bytes(10)?; // Documented uncounted base in the producer fixture.
        let x = input.read_f64()?;
        if !matches!(self.0, BadOutput::UnconsumedBytes) {
            input.read_bytes(16)?;
        }
        match self.0 {
            BadOutput::Missing => Ok(()),
            BadOutput::Duplicate => {
                output.set(b"x", ScalarValue::F64(x))?;
                output.set(b"x", ScalarValue::F64(x))
            }
            BadOutput::WrongType => output.set(b"x", ScalarValue::U32(1)),
            BadOutput::UnknownField => output.set(b"y", ScalarValue::F64(x)),
            BadOutput::UnconsumedBytes => output.set(b"x", ScalarValue::F64(x)),
        }
    }
}
#[test]
fn checked_codec_outputs_reject_incomplete_duplicate_wrong_type_and_unconsumed_input() {
    let file = RootFile::from_source(
        MemorySource::new(PHYSICS),
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"v3").unwrap().unwrap();
    for mode in [
        BadOutput::Missing,
        BadOutput::Duplicate,
        BadOutput::WrongType,
        BadOutput::UnknownField,
        BadOutput::UnconsumedBytes,
    ] {
        let mut registry = DecoderRegistry::standard();
        registry
            .register(
                b"TVector3",
                3,
                Rc::new(BadFactory(mode)),
                RegistrationPolicy::Replace,
            )
            .unwrap();
        let plan = file.prepare_object(&key, &registry).unwrap();
        let baseline = file.accounting().retained_bytes;
        let error = file.load_object(&plan).err().unwrap();
        assert_eq!(
            error.kind,
            if matches!(mode, BadOutput::UnconsumedBytes) {
                ErrorKind::Malformed
            } else {
                ErrorKind::InvalidRequest
            }
        );
        assert_eq!(error.object_context().unwrap().source.name(), b"TVector3");
        assert_eq!(file.accounting().retained_bytes, baseline);
    }
}

struct ForeignChild(PreparedDecoder);
impl DecoderFactory for ForeignChild {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        let schema = Schema::record(
            &request.memory_budget(),
            b"foreign-child-test",
            &[RecordField {
                name: b"base",
                value: FieldType::Record(self.0.schema()),
            }],
        )?;
        request.finish(
            schema,
            DecoderFraming::Counted,
            ForeignChild(self.0.clone()),
        )
    }
}
impl DecoderPlan for ForeignChild {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        input.decode_child(&self.0, b"base", output)?;
        input.read_bytes(24)?;
        Ok(())
    }
}
#[test]
fn nested_dispatch_cannot_move_codec_workspace_to_another_file_owner() {
    let first = RootFile::from_source(
        MemorySource::new(PHYSICS),
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    let keys = first.key_catalog();
    let captured = Rc::new(std::cell::RefCell::new(None));
    let mut registry = DecoderRegistry::standard();
    registry
        .register(
            b"TVector3",
            3,
            Rc::new(CaptureFactory {
                captured: captured.clone(),
            }),
            RegistrationPolicy::Replace,
        )
        .unwrap();
    let _plan = first
        .prepare_object(&keys.key_latest(b"v3").unwrap().unwrap(), &registry)
        .unwrap();
    let foreign = captured.borrow_mut().take().unwrap();
    let second = RootFile::from_source(
        MemorySource::new(PHYSICS),
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    let second_keys = second.key_catalog();
    registry
        .register(
            b"TVector3",
            3,
            Rc::new(ForeignChild(foreign)),
            RegistrationPolicy::Replace,
        )
        .unwrap();
    let plan = second
        .prepare_object(&second_keys.key_latest(b"v3").unwrap().unwrap(), &registry)
        .unwrap();
    let before_first = first.accounting().retained_bytes;
    let before_second = second.accounting().retained_bytes;
    let error = second
        .load_object(&plan)
        .err()
        .expect("foreign child must be rejected before decode");
    assert_eq!(error.kind, ErrorKind::InvalidHandle);
    assert_eq!(first.accounting().retained_bytes, before_first);
    assert_eq!(second.accounting().retained_bytes, before_second);
}
