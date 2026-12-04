use std::rc::Rc;

use froot::io::MemorySource;
use froot::{
    DecodeContext, DecodeRequest, DecodeTransport, DecoderFactory, DecoderFraming, DecoderPlan,
    DecoderRegistry, DenseSequenceBuilder, Error, ErrorKind, FieldType, MemberwiseDecodeContext,
    MemberwiseDecodeRequest, MemberwiseDecoderFactory, MemberwiseDecoderPlan, PreparedDecoder,
    PreparedMemberwiseDecoder, PrimitiveType, ReadOptions, RecordBuilder, RecordField, RecordView,
    RegistrationPolicy, RootFile, Schema,
};

const EVENTS: &[u8] = include_bytes!("fixtures/clones_memberwise/events.root");
const OBJECTWISE: &[u8] = include_bytes!("fixtures/clones_dense/dense.root");
const LENGTHS: [usize; 9] = [0, 3, 1, 5, 0, 2, 4, 1, 0];

fn assert_collection(record: &RecordView, branch: &[u8], entry: u32, length: usize, bits: u32) {
    let field = |name: &[u8]| record.field_named(name).unwrap().unwrap();
    assert_eq!(record.i32(&field(b"lower_bound")).unwrap(), -3);
    let name: &[u8] = if entry % 2 == 1 {
        b"dense-\xff-name"
    } else {
        b"empty-dense"
    };
    assert_eq!(record.bytes(&field(b"name")).unwrap(), name);
    let base = record.record(&field(b"TObject")).unwrap();
    assert_eq!(
        base.u32(&base.field_named(b"fUniqueID").unwrap().unwrap())
            .unwrap(),
        50 + entry
    );
    assert_eq!(
        base.u32(&base.field_named(b"fBits").unwrap().unwrap())
            .unwrap(),
        bits
    );
    let slots = record.sequence(&field(b"elements")).unwrap();
    assert_eq!(slots.len(), length);
    let class = slots.source_class().unwrap();
    let four = branch == b"p4s";
    if four {
        assert_eq!(class.name(), b"TLorentzVector");
        assert_eq!(class.version(), 4);
        assert_eq!(class.checksum(), Some(0xe3dec1a1));
    } else {
        assert_eq!(class.name(), b"TVector3");
        assert_eq!(class.version(), 3);
        assert_eq!(class.checksum(), Some(0xabb6be1e));
    }
    for slot in 0..length {
        let row = slots.optional_row(slot).unwrap().unwrap();
        let base = row
            .record(&row.field_named(b"TObject").unwrap().unwrap())
            .unwrap();
        let id = base
            .u32(&base.field_named(b"fUniqueID").unwrap().unwrap())
            .unwrap();
        assert_eq!(id, entry * 1000 + slot as u32);
        let x = f64::from(entry) * 100. + slot as f64 + 0.25;
        let vector = if four {
            assert_eq!(
                row.f64(&row.field_named(b"fE").unwrap().unwrap()).unwrap(),
                x + 10.
            );
            row.record(&row.field_named(b"fP").unwrap().unwrap())
                .unwrap()
        } else {
            row
        };
        for (axis, expected) in [(b"fX", x), (b"fY", -x), (b"fZ", x + 0.5)] {
            assert_eq!(
                vector
                    .f64(&vector.field_named(axis).unwrap().unwrap())
                    .unwrap(),
                expected
            );
        }
    }
}

#[test]
fn dense_bypass_keys_and_events_match_objectwise_values_and_preserve_transport() {
    for (bytes, transport, bits) in [
        (EVENTS, DecodeTransport::Memberwise, 0x1100),
        (OBJECTWISE, DecodeTransport::Objectwise, 0x0100),
    ] {
        let file = RootFile::from_source(
            MemorySource::new(bytes),
            ReadOptions::with_budget(800_000).unwrap(),
        )
        .unwrap();
        let keys = file.key_catalog();
        let tree = file
            .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        for branch in [b"p4s", b"v3s"] {
            let key = keys.key_latest(branch).unwrap().unwrap();
            let plan = file
                .prepare_object(&key, &DecoderRegistry::standard())
                .unwrap();
            assert_eq!(plan.transport(), transport);
            assert_collection(
                &file.load_object(&plan).unwrap().record(),
                branch,
                1,
                4,
                bits,
            );
            let field = tree.schema().field_named(branch).unwrap().unwrap();
            let plan = tree.prepare(&field).unwrap();
            assert_eq!(plan.transport(), Some(transport));
            for (range, cap) in [(0..9, 1), (0..9, 4), (2..8, 9)] {
                let mut seen = Vec::new();
                let mut reader = plan.reader(range.clone(), cap, 50_000).unwrap();
                for result in reader.batches() {
                    let batch = result.unwrap();
                    let record = batch.column(plan.field()).unwrap().as_record().unwrap();
                    let elements = record.field_named(b"elements").unwrap().unwrap();
                    let columns = record.column(&elements).unwrap().as_sequence().unwrap();
                    assert!(
                        columns
                            .optional_elements()
                            .unwrap()
                            .validity()
                            .iter()
                            .all(|byte| *byte == 1)
                    );
                    for index in 0..batch.len() {
                        let entry = batch.entry_at(index).unwrap();
                        seen.push(entry);
                        assert_collection(
                            &record.row(index).unwrap(),
                            branch,
                            entry as u32,
                            LENGTHS[entry as usize],
                            bits,
                        );
                    }
                }
                assert_eq!(seen, range.collect::<Vec<_>>());
            }
        }
    }
}

#[test]
fn invalid_memberwise_extent_and_nested_version_report_the_actual_wire_context() {
    // Mutations address the count and second embedded TVector3 in manifest.json.
    for (offset, replacement, slot, class, transport, version) in [
        (
            451,
            &(-4i32).to_be_bytes()[..],
            None,
            &b"TClonesArray"[..],
            DecodeTransport::Memberwise,
            None,
        ),
        (
            543,
            &[0, 2][..],
            Some(1),
            &b"TVector3"[..],
            DecodeTransport::Objectwise,
            Some(2),
        ),
    ] {
        let mut bytes = EVENTS.to_vec();
        bytes[offset..offset + replacement.len()].copy_from_slice(replacement);
        let file = RootFile::from_source(
            MemorySource::new(bytes),
            ReadOptions::with_budget(800_000).unwrap(),
        )
        .unwrap();
        let key_catalog = file.key_catalog();
        let key = key_catalog.key_latest(b"p4s").unwrap().unwrap();
        let plan = file
            .prepare_object(&key, &DecoderRegistry::standard())
            .unwrap();
        let baseline = file.accounting().retained_bytes;
        let error = file.load_object(&plan).err().unwrap();
        assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
        assert_eq!(error.element_index(), slot);
        let context = error.object_context().unwrap();
        assert_eq!(context.source.name(), class);
        assert_eq!(context.transport, transport);
        assert_eq!(context.observed_version, version);
        assert_eq!(context.key_offset, Some(key.offset()));
        assert_eq!(file.accounting().retained_bytes, baseline);
    }
}

#[test]
fn a_later_event_cannot_change_the_frozen_collection_transport() {
    let mut bytes = EVENTS.to_vec();
    // Clear the bypass bit in event six, at the offset in manifest.json.
    bytes[3198] &= !0x10;
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(800_000).unwrap(),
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
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.read_context.as_ref().unwrap().entries, Some(6..7));
    assert_eq!(
        error.object_context().unwrap().transport,
        DecodeTransport::Memberwise
    );
    assert!(reader.try_next_batch().unwrap().is_none());
    assert_eq!(first.entry_range(), 0..3);
    let record = second.column(plan.field()).unwrap().as_record().unwrap();
    assert_collection(&record.row(2).unwrap(), b"p4s", 5, 2, 0x1100);
}

struct RejectObjectwise;
impl DecoderFactory for RejectObjectwise {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        Err(request.error(ErrorKind::Configuration, "objectwise TVector3 selected"))
    }
}

struct OmitSlots;
impl MemberwiseDecoderFactory for OmitSlots {
    fn prepare(
        &self,
        request: &MemberwiseDecodeRequest<'_>,
    ) -> Result<PreparedMemberwiseDecoder, Error> {
        let schema = Schema::record(
            &request.memory_budget(),
            b"TVector3",
            &[RecordField {
                name: b"fX",
                value: FieldType::Primitive(PrimitiveType::F64),
            }],
        )?;
        request.finish(schema, 34, Self)
    }
}
impl MemberwiseDecoderPlan for OmitSlots {
    fn decode(
        &self,
        input: &mut MemberwiseDecodeContext<'_>,
        output: &mut DenseSequenceBuilder<'_, '_>,
    ) -> Result<(), Error> {
        input.take_block(output.len(), 34)?;
        Ok(())
    }
}

struct PreMarkAbsent;
struct AbsentSlots(PreparedMemberwiseDecoder);
impl DecoderFactory for PreMarkAbsent {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        let child = request.prepare_memberwise_child(b"TVector3", 3)?;
        let schema = Schema::record(
            &request.memory_budget(),
            b"TClonesArray",
            &[RecordField {
                name: b"elements",
                value: FieldType::SequenceOptional(child.schema()),
            }],
        )?;
        request.finish(schema, DecoderFraming::Counted, AbsentSlots(child))
    }
}
impl DecoderPlan for AbsentSlots {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        // The pinned v3s key uses a 48-byte envelope including its outer frame.
        input.read_bytes(48 - 6)?;
        let mut slots = output.sequence(b"elements", 4)?;
        for slot in 0..slots.len() {
            slots.absent(slot)?;
        }
        input.decode_memberwise(&self.0, &mut slots)
    }
}

#[test]
fn a_memberwise_codec_cannot_publish_premarked_absent_slots() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"v3s").unwrap().unwrap();
    let mut registry = DecoderRegistry::standard();
    registry
        .register(
            b"TClonesArray",
            4,
            Rc::new(PreMarkAbsent),
            RegistrationPolicy::Replace,
        )
        .unwrap();
    registry
        .register_memberwise(
            b"TVector3",
            3,
            Rc::new(OmitSlots),
            RegistrationPolicy::Replace,
        )
        .unwrap();
    let plan = file.prepare_object(&key, &registry).unwrap();
    let error = file
        .load_object(&plan)
        .err()
        .expect("absent slots cannot satisfy a dense plan");
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    assert_eq!(error.element_index(), Some(0));
}

#[test]
fn exact_memberwise_registration_is_independent_and_must_complete_every_slot() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let vector = keys.key_latest(b"v3s").unwrap().unwrap();
    let lorentz = keys.key_latest(b"p4s").unwrap().unwrap();
    let mut registry = DecoderRegistry::standard();
    registry
        .register(
            b"TVector3",
            3,
            Rc::new(RejectObjectwise),
            RegistrationPolicy::Replace,
        )
        .unwrap();
    let standard_memberwise = file.prepare_object(&vector, &registry).unwrap();
    assert!(file.load_object(&standard_memberwise).is_ok());
    let error = file.prepare_object(&lorentz, &registry).err().unwrap();
    assert_eq!(error.kind, ErrorKind::Configuration);
    assert_eq!(
        error.object_context().unwrap().transport,
        DecodeTransport::Objectwise
    );
    registry
        .register_memberwise(
            b"TVector3",
            3,
            Rc::new(OmitSlots),
            RegistrationPolicy::Replace,
        )
        .unwrap();
    let plan = file.prepare_object(&vector, &registry).unwrap();
    let baseline = file.accounting().retained_bytes;
    let error = file.load_object(&plan).err().unwrap();
    assert_eq!(error.kind, ErrorKind::InvalidRequest, "{error}");
    assert_eq!(error.element_index(), Some(0));
    assert_eq!(
        error.object_context().unwrap().transport,
        DecodeTransport::Memberwise
    );
    assert_eq!(file.accounting().retained_bytes, baseline);
    assert!(file.load_object(&standard_memberwise).is_ok());
}
