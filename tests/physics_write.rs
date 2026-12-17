use froot::io::MemorySource;
use froot::{
    DecoderRegistry, EncodeTarget, EncoderRegistry, FileWriter, ReadOptions, RootFile, WriteOptions,
};
use froot::{
    EncodeContext, EncodeRequest, EncoderCapabilities, EncoderFactory, EncoderFraming, EncoderPlan,
    Error, ErrorKind, FieldType, PreparedEncoder, PrimitiveType, RecordField, RecordView,
    RegistrationPolicy, Schema, WriterState,
};
use std::io::Cursor;
use std::{cell::Cell, rc::Rc};

const PHYSICS: &[u8] = include_bytes!("fixtures/physics/physics.root");
const EVENTS: &[u8] = include_bytes!("fixtures/physics_events/events.root");

#[test]
fn standalone_physics_output_has_declared_targets_and_retained_values() {
    let source = RootFile::from_source(
        MemorySource::new(PHYSICS),
        ReadOptions::with_budget(200_000).unwrap(),
    )
    .unwrap();
    let keys = source.key_catalog();
    for (name, class, version) in [
        (b"p4".as_slice(), b"TLorentzVector".as_slice(), 4),
        (b"v3", b"TVector3", 3),
    ] {
        let plan = source
            .prepare_object(
                &keys.key_latest(name).unwrap().unwrap(),
                &DecoderRegistry::standard(),
            )
            .unwrap();
        let value = source.load_object(&plan).unwrap();
        let mut writer = FileWriter::new_object(
            Cursor::new(Vec::new()),
            name,
            EncodeTarget::objectwise(class, version),
            &EncoderRegistry::standard(),
            WriteOptions::new(200_000, 7).unwrap(),
        )
        .unwrap();
        writer.write_object(value.record()).unwrap();
        let output = writer.finish().unwrap();
        let readback = RootFile::from_source(
            MemorySource::new(output.destination.into_inner()),
            ReadOptions::with_budget(200_000).unwrap(),
        )
        .unwrap();
        let output_keys = readback.key_catalog();
        let key = output_keys.key_latest(name).unwrap().unwrap();
        assert_eq!(key.class_name(), class);
        let plan = readback
            .prepare_object(&key, &DecoderRegistry::standard())
            .unwrap();
        assert_eq!(plan.source_class().version(), version);
        let value = readback.load_object(&plan).unwrap();
        let record = value.record();
        let member = record
            .field_named(if version == 4 { b"fE" } else { b"fX" })
            .unwrap()
            .unwrap();
        assert_eq!(
            record.f64(&member).unwrap().to_bits(),
            if version == 4 {
                10.5f64.to_bits()
            } else {
                (-0.0f64).to_bits()
            }
        );
    }
}

#[test]
fn unsplit_physics_events_are_finalized_across_append_and_basket_boundaries() {
    let source = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(300_000).unwrap(),
    )
    .unwrap();
    let keys = source.key_catalog();
    let tree = source
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    for (name, class, version) in [
        (b"p4".as_slice(), b"TLorentzVector".as_slice(), 4),
        (b"v3", b"TVector3", 3),
    ] {
        let input_plan = tree
            .prepare(&tree.schema().field_named(name).unwrap().unwrap())
            .unwrap();
        for count in [0, 19] {
            let mut writer = FileWriter::new_record_tree(
                Cursor::new(Vec::new()),
                b"events",
                name,
                EncodeTarget::objectwise(class, version),
                &EncoderRegistry::standard(),
                WriteOptions::new(300_000, 7).unwrap(),
            )
            .unwrap();
            let mut reader = input_plan.reader(0..count, 5, 10_000).unwrap();
            for result in reader.batches() {
                let batch = result.unwrap();
                writer
                    .append_records(
                        batch
                            .column(input_plan.field())
                            .unwrap()
                            .as_record()
                            .unwrap(),
                    )
                    .unwrap();
            }
            let output = writer.finish().unwrap();
            assert_eq!(output.entries, count);
            let output = RootFile::from_source(
                MemorySource::new(output.destination.into_inner()),
                ReadOptions::with_budget(300_000).unwrap(),
            )
            .unwrap();
            let keys = output.key_catalog();
            let tree = output
                .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
                .unwrap();
            assert_eq!(tree.entries(), count);
            let plan = tree
                .prepare(&tree.schema().field_named(name).unwrap().unwrap())
                .unwrap();
            assert_eq!(plan.source_class().unwrap().version(), version);
            let mut reader = plan.reader(0..count, 6, 10_000).unwrap();
            let mut seen = 0;
            for result in reader.batches() {
                let batch = result.unwrap();
                let record = batch.column(plan.field()).unwrap().as_record().unwrap();
                let coordinate = record
                    .field_named(if version == 4 { b"fE" } else { b"fX" })
                    .unwrap()
                    .unwrap();
                let values = record.column(&coordinate).unwrap().as_f64().unwrap();
                for &value in values {
                    assert_eq!(
                        value,
                        if version == 4 {
                            seen as f64 + 10.5
                        } else {
                            -(seen as f64) - 0.25
                        }
                    );
                    seen += 1;
                }
            }
            assert_eq!(seen, count);
        }
    }
}

// A write-only, sequential external encoder, using only checked public inputs.
struct BaseEncoder {
    workspace: usize,
    fail_id: Rc<Cell<Option<u32>>>,
    fields: Option<[froot::FieldHandle; 2]>,
}
impl EncoderFactory for BaseEncoder {
    fn prepare(&self, request: &EncodeRequest<'_>) -> Result<PreparedEncoder, Error> {
        let schema = Schema::record(
            &request.memory_budget(),
            b"application-base",
            &[
                RecordField {
                    name: b"fUniqueID",
                    value: FieldType::Primitive(PrimitiveType::U32),
                },
                RecordField {
                    name: b"fBits",
                    value: FieldType::Primitive(PrimitiveType::U32),
                },
            ],
        )?;
        let fields = [
            schema.field_named(b"fUniqueID")?.unwrap(),
            schema.field_named(b"fBits")?.unwrap(),
        ];
        request.finish(
            schema,
            EncoderFraming::UncountedVersion,
            EncoderCapabilities::OBJECTWISE,
            8,
            &[],
            BaseEncoder {
                workspace: self.workspace,
                fail_id: self.fail_id.clone(),
                fields: Some(fields),
            },
        )
    }
}
impl EncoderPlan for BaseEncoder {
    fn encode(&self, input: RecordView<'_>, output: &mut EncodeContext<'_>) -> Result<(), Error> {
        let _workspace = output.workspace(self.workspace)?;
        let fields = self.fields.as_ref().expect("prepared input handles");
        let id = input.u32(&fields[0])?;
        output.write_u32(id)?;
        if self.fail_id.get() == Some(id) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "application encoder rejected an ID",
            ));
        }
        output.write_u32(input.u32(&fields[1])?)
    }
}
fn with_base_encoder(workspace: usize, fail_id: Rc<Cell<Option<u32>>>) -> EncoderRegistry {
    let mut registry = EncoderRegistry::standard();
    registry
        .register(
            b"TObject",
            1,
            Rc::new(BaseEncoder {
                workspace,
                fail_id,
                fields: None,
            }),
            RegistrationPolicy::Replace,
        )
        .unwrap();
    registry
}

#[test]
fn external_encoder_plans_are_frozen_and_partial_encoding_is_terminal() {
    let source = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(300_000).unwrap(),
    )
    .unwrap();
    let keys = source.key_catalog();
    let tree = source
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let plan = tree
        .prepare(&tree.schema().field_named(b"p4").unwrap().unwrap())
        .unwrap();
    let batch = plan
        .reader(0..6, 6, 10_000)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let input = batch.column(plan.field()).unwrap().as_record().unwrap();
    let failure = Rc::new(Cell::new(None));
    let mut registry = with_base_encoder(32, failure.clone());
    let mut good = FileWriter::new_record_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"p4",
        EncodeTarget::objectwise(b"TLorentzVector", 4),
        &registry,
        WriteOptions::new(300_000, 2).unwrap(),
    )
    .unwrap();
    registry
        .register(
            b"TObject",
            1,
            Rc::new(BaseEncoder {
                workspace: 32,
                fail_id: Rc::new(Cell::new(Some(19))),
                fields: None,
            }),
            RegistrationPolicy::Replace,
        )
        .unwrap();
    let mut failing = FileWriter::new_record_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"p4",
        EncodeTarget::objectwise(b"TLorentzVector", 4),
        &registry,
        WriteOptions::new(300_000, 2).unwrap(),
    )
    .unwrap();
    drop(registry);
    assert_eq!(good.encoder().unwrap().target().version(), 4);
    assert_eq!(
        good.encoder().unwrap().capabilities(),
        EncoderCapabilities::OBJECTWISE
    );
    let child_targets: Vec<_> = good
        .encoder()
        .unwrap()
        .target()
        .members()
        .filter_map(|member| member.child_target())
        .map(|target| (target.name, target.version))
        .collect();
    assert_eq!(
        child_targets,
        vec![(b"TObject".as_slice(), 1), (b"TVector3".as_slice(), 3)]
    );
    good.append_records(input).unwrap();
    assert_eq!(good.finish().unwrap().entries, 6);
    let error = failing.append_records(input).unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    assert_eq!(failing.entries(), 2);
    assert_eq!(failing.state(), WriterState::Failed);
    assert_eq!(error.encode_context().unwrap().target.name(), b"TObject");
    assert_eq!(error.encode_context().unwrap().entries, Some(2..3));
    assert_eq!(
        failing.append_records(input).unwrap_err().context,
        error.context
    );
    assert_eq!(failing.flush().unwrap_err().context, error.context);
    let aborted = failing.finish().err().unwrap();
    assert_eq!(aborted.progress.accepted_entries, 2);
    assert!(
        RootFile::from_source(
            MemorySource::new(aborted.destination.into_inner()),
            ReadOptions::with_budget(300_000).unwrap()
        )
        .is_err()
    );
    assert_eq!(input.len(), 6);
}

#[test]
fn input_and_budget_preflight_refusals_are_recoverable_but_encoder_workspace_failure_is_terminal() {
    let source = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(300_000).unwrap(),
    )
    .unwrap();
    let keys = source.key_catalog();
    let tree = source
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let p4 = tree
        .prepare(&tree.schema().field_named(b"p4").unwrap().unwrap())
        .unwrap();
    let v3 = tree
        .prepare(&tree.schema().field_named(b"v3").unwrap().unwrap())
        .unwrap();
    let p4_batch = p4
        .reader(0..2, 2, 10_000)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let v3_batch = v3
        .reader(0..2, 2, 10_000)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let input = p4_batch.column(p4.field()).unwrap().as_record().unwrap();
    let mut writer = FileWriter::new_record_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"p4",
        EncodeTarget::objectwise(b"TLorentzVector", 4),
        &EncoderRegistry::standard(),
        WriteOptions::new(300_000, 7).unwrap(),
    )
    .unwrap();
    assert_eq!(
        writer
            .append_records(v3_batch.column(v3.field()).unwrap().as_record().unwrap())
            .unwrap_err()
            .kind,
        ErrorKind::InvalidRequest
    );
    let budget = writer.memory_budget();
    let baseline = budget.snapshot().retained_bytes;
    budget.set_limit(baseline + 1).unwrap();
    assert_eq!(
        writer.append_records(input).unwrap_err().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(writer.state(), WriterState::Open);
    assert_eq!(writer.entries(), 0);
    assert_eq!(budget.snapshot().retained_bytes, baseline);
    budget.set_limit(300_000).unwrap();
    writer.append_records(input).unwrap();
    assert_eq!(writer.finish().unwrap().entries, 2);

    let registry = with_base_encoder(50_000, Rc::new(Cell::new(None)));
    let mut writer = FileWriter::new_record_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"p4",
        EncodeTarget::objectwise(b"TLorentzVector", 4),
        &registry,
        WriteOptions::new(300_000, 1).unwrap(),
    )
    .unwrap();
    writer.append_records(input).unwrap();
    let budget = writer.memory_budget();
    budget
        .set_limit(budget.snapshot().retained_bytes + 5000)
        .unwrap();
    let error = writer.append_records(input).unwrap_err();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(error.context, "encoder workspace");
    assert_eq!(error.encode_context().unwrap().target.name(), b"TObject");
    assert_eq!(writer.state(), WriterState::Failed);
    assert_eq!(writer.entries(), 2);
    assert_eq!(error.encode_context().unwrap().entries, Some(2..3));
    budget.set_limit(300_000).unwrap();
    let failure = writer.finish().err().unwrap();
    assert_eq!(failure.progress.accepted_entries, 2);
    assert!(
        RootFile::from_source(
            MemorySource::new(failure.destination.into_inner()),
            ReadOptions::with_budget(300_000).unwrap()
        )
        .is_err()
    );
}

struct ConflictFactory;
impl EncoderFactory for ConflictFactory {
    fn prepare(&self, request: &EncodeRequest<'_>) -> Result<PreparedEncoder, Error> {
        request.prepare_child(b"TObject", 2)
    }
}
#[test]
fn unavailable_targets_and_conflicting_children_fail_before_output_bootstrap() {
    for target in [
        EncodeTarget::objectwise(b"TLorentzVector", 3),
        EncodeTarget {
            name: b"TVector3",
            version: 3,
            transport: froot::EncodeTransport::Split,
        },
    ] {
        let failure = FileWriter::new_record_tree(
            Cursor::new(Vec::new()),
            b"events",
            b"p4",
            target,
            &EncoderRegistry::standard(),
            WriteOptions::new(300_000, 7).unwrap(),
        )
        .err()
        .unwrap();
        assert!(failure.destination.into_inner().is_empty());
        assert_eq!(failure.error.kind, ErrorKind::Unsupported);
        assert_eq!(failure.progress.stage, froot::WriteStage::Untouched);
    }
    let mut registry = EncoderRegistry::standard();
    registry
        .register(
            b"TLorentzVector",
            4,
            Rc::new(ConflictFactory),
            RegistrationPolicy::Replace,
        )
        .unwrap();
    let failure = FileWriter::new_record_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"p4",
        EncodeTarget::objectwise(b"TLorentzVector", 4),
        &registry,
        WriteOptions::new(300_000, 7).unwrap(),
    )
    .err()
    .unwrap();
    assert!(failure.destination.into_inner().is_empty());
    assert_eq!(failure.error.kind, ErrorKind::InvalidRequest);
    assert_eq!(failure.error.encode_context().unwrap().stage, "prepare");
    let failure = FileWriter::new_record_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"p4",
        EncodeTarget::objectwise(b"TLorentzVector", 4),
        &EncoderRegistry::empty(),
        WriteOptions::new(300_000, 7).unwrap(),
    )
    .err()
    .unwrap();
    assert!(failure.destination.into_inner().is_empty());
}

struct FaultSink {
    inner: Cursor<Vec<u8>>,
    fail_at: Rc<Cell<u64>>,
    calls: Rc<Cell<usize>>,
    fail_flush: bool,
}
impl std::io::Write for FaultSink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.calls.set(self.calls.get() + 1);
        let remaining = self.fail_at.get().saturating_sub(self.inner.position()) as usize;
        if remaining == 0 {
            return Err(std::io::Error::other(
                "injected physics destination failure",
            ));
        }
        self.inner.write(&bytes[..bytes.len().min(remaining)])
    }
    fn flush(&mut self) -> std::io::Result<()> {
        if self.fail_flush {
            Err(std::io::Error::other(
                "injected physics final flush failure",
            ))
        } else {
            Ok(())
        }
    }
}
impl std::io::Seek for FaultSink {
    fn seek(&mut self, from: std::io::SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(from)
    }
}
#[test]
fn partial_destination_failure_stops_emission_and_late_flush_retains_finalized_output() {
    let source = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(300_000).unwrap(),
    )
    .unwrap();
    let keys = source.key_catalog();
    let tree = source
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let plan = tree
        .prepare(&tree.schema().field_named(b"p4").unwrap().unwrap())
        .unwrap();
    let batch = plan
        .reader(0..2, 2, 10_000)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let input = batch.column(plan.field()).unwrap().as_record().unwrap();
    let fail_at = Rc::new(Cell::new(u64::MAX));
    let calls = Rc::new(Cell::new(0));
    let mut writer = FileWriter::new_record_tree(
        FaultSink {
            inner: Cursor::new(Vec::new()),
            fail_at: fail_at.clone(),
            calls: calls.clone(),
            fail_flush: false,
        },
        b"events",
        b"p4",
        EncodeTarget::objectwise(b"TLorentzVector", 4),
        &EncoderRegistry::standard(),
        WriteOptions::new(300_000, 2).unwrap(),
    )
    .unwrap();
    fail_at.set(230); // Bootstrap is complete; the first emitted basket writes partially.
    let error = writer.append_records(input).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Io);
    let count = calls.get();
    assert!(writer.flush().is_err());
    assert!(writer.append_records(input).is_err());
    let failure = writer.finish().err().unwrap();
    assert_eq!(calls.get(), count);
    assert_eq!(failure.destination.inner.get_ref().len(), 230);
    assert_eq!(failure.progress.stage, froot::WriteStage::Incomplete);
    assert!(
        std::error::Error::source(&failure.error)
            .unwrap()
            .to_string()
            .contains("injected physics destination failure")
    );

    let mut writer = FileWriter::new_record_tree(
        FaultSink {
            inner: Cursor::new(Vec::new()),
            fail_at: Rc::new(Cell::new(u64::MAX)),
            calls: Rc::new(Cell::new(0)),
            fail_flush: true,
        },
        b"events",
        b"p4",
        EncodeTarget::objectwise(b"TLorentzVector", 4),
        &EncoderRegistry::standard(),
        WriteOptions::new(300_000, 7).unwrap(),
    )
    .unwrap();
    writer.append_records(input).unwrap();
    let failure = writer.finish().err().unwrap();
    assert_eq!(failure.progress.stage, froot::WriteStage::Finalized);
    assert_eq!(failure.progress.accepted_entries, 2);
    let output = RootFile::from_source(
        MemorySource::new(failure.destination.inner.into_inner()),
        ReadOptions::with_budget(300_000).unwrap(),
    )
    .unwrap();
    assert_eq!(
        output
            .open_tree(&output.key_catalog().key_latest(b"events").unwrap().unwrap())
            .unwrap()
            .entries(),
        2
    );
}
