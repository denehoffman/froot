use froot::io::MemorySource;
use froot::{ReadOptions, RecordView, RootFile, Shape, SourceBasis};

const PRODUCER: &[u8] = include_bytes!("fixtures/rntuple_clones/producer.root");
const EXTENTS: [usize; 9] = [0, 3, 4, 8, 4, 5, 2, 6, 0];
const MASKS: [u16; 9] = [0, 7, 5, 5, 10, 0, 3, 1, 0];

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(262_144).unwrap(),
    )
    .unwrap()
}

fn base(record: RecordView<'_>, id: u32, bits: u32) {
    let base = record
        .record(&record.field_named(b"TObject").unwrap().unwrap())
        .unwrap();
    assert_eq!(
        base.u32(&base.field_named(b"fUniqueID").unwrap().unwrap())
            .unwrap(),
        id
    );
    assert_eq!(
        base.u32(&base.field_named(b"fBits").unwrap().unwrap())
            .unwrap()
            & !0x0300_0000,
        bits
    );
}

fn f64_at(record: RecordView<'_>, name: &[u8]) -> f64 {
    record
        .f64(&record.field_named(name).unwrap().unwrap())
        .unwrap()
}

fn check_row(record: RecordView<'_>, row: usize, lorentz: bool) {
    let field = |name| record.field_named(name).unwrap().unwrap();
    let name: &[u8] = if row.is_multiple_of(2) {
        b"dense-even"
    } else {
        b"sparse-\xff-name"
    };
    assert_eq!(record.bytes(&field(b"name")).unwrap(), name);
    assert_eq!(
        record.i32(&field(b"lower_bound")).unwrap(),
        if row.is_multiple_of(2) { 2 } else { -3 }
    );
    base(record, (70 + row) as u32, 1 << 9);

    let slots = record.sequence(&field(b"elements")).unwrap();
    let (class, version) = if lorentz {
        (&b"TLorentzVector"[..], 4)
    } else {
        (&b"TVector3"[..], 3)
    };
    let source = slots.source_class().unwrap();
    assert_eq!((source.name(), source.version()), (class, version));
    assert_eq!(slots.len(), EXTENTS[row]);
    for slot in 0..slots.len() {
        let present = MASKS[row] & (1 << slot) != 0;
        let item = slots.optional_row(slot).unwrap();
        assert_eq!(item.is_some(), present);
        if let Some(item) = item {
            let expected_bits = if !(row + slot).is_multiple_of(2) {
                1 << 20
            } else {
                0
            };
            base(item, (1000 * row + slot) as u32, expected_bits);
            let x = (row * 100 + slot) as f64 + 0.25;
            let position = if lorentz {
                assert_eq!(f64_at(item, b"fE"), x + 10.);
                let momentum = item
                    .record(&item.field_named(b"fP").unwrap().unwrap())
                    .unwrap();
                let momentum_bits = if (row + slot).is_multiple_of(2) {
                    1 << 21
                } else {
                    0
                };
                base(momentum, (2000 * row + slot + 1) as u32, momentum_bits);
                momentum
            } else {
                item
            };
            for (member, value) in [(b"fX", x), (b"fY", -x), (b"fZ", x + 0.5)] {
                assert_eq!(f64_at(position, member), value);
            }
        }
    }
}

fn check_readback(bytes: &[u8], basis: SourceBasis, fields: &[(&[u8], bool)]) {
    let file = open(bytes);
    let keys = file.key_catalog();
    let dataset = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(dataset.entries(), 9);
    for &(name, lorentz) in fields {
        let field = dataset.schema().field_named(name).unwrap().unwrap();
        assert_eq!(field.shape(), Some(Shape::Record));
        let plan = dataset.prepare(&field).unwrap();
        assert_eq!(plan.physical_columns().count(), 2);
        for (entries, cap) in [(0..9, 4), (2..8, 3), (5..6, 1)] {
            let mut reader = plan.reader(entries.clone(), cap, 16_384).unwrap();
            let mut expected = entries;
            for batch in reader.batches() {
                let batch = batch.unwrap();
                let source = batch.source_class().unwrap();
                assert_eq!(source.name(), b"TClonesArray");
                assert_eq!(source.version(), 4);
                assert_eq!(source.checksum(), Some(0xb6c0ca63));
                assert_eq!(source.basis(), basis);
                let records = batch.column(&field).unwrap().as_record().unwrap();
                for (local, entry) in batch.entry_range().enumerate() {
                    assert_eq!(Some(entry), expected.next());
                    check_row(records.row(local).unwrap(), entry as usize, lorentz);
                }
            }
            assert!(expected.is_empty());
        }
    }
}

#[test]
fn reads_root_objectwise_collections_with_dense_sparse_and_trailing_empty_slots() {
    check_readback(
        PRODUCER,
        SourceBasis::KnownCollection,
        &[(b"p4s", true), (b"v3s", false)],
    );
}

#[test]
fn writes_objectwise_collections_with_the_explicit_slot_class() {
    use froot::{
        EncodeTarget, EncoderRegistry, ErrorKind, FieldValues, PrimitiveSlice, PrimitiveType,
        RNTupleFieldTarget, RNTupleInput, RNTupleWriteField, RNTupleWriteOptions, RNTupleWriter,
        WriterState,
    };
    use std::io::Cursor;

    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    for (name, lorentz, element) in [
        (
            &b"p4s"[..],
            true,
            EncodeTarget::objectwise(b"TLorentzVector", 4),
        ),
        (&b"v3s"[..], false, EncodeTarget::objectwise(b"TVector3", 3)),
    ] {
        let field = ntuple.schema().field_named(name).unwrap().unwrap();
        let plan = ntuple.prepare(&field).unwrap();
        let fields = [
            RNTupleWriteField::Native(RNTupleFieldTarget {
                name: b"row",
                primitive: PrimitiveType::I32,
                dimensions: &[],
            }),
            RNTupleWriteField::CustomStreamed {
                name,
                target: EncodeTarget::objectwise(b"TClonesArray", 4),
            },
        ];
        let make = |max_slots| {
            let mut encoders = EncoderRegistry::standard();
            encoders.register_clones(element, max_slots, 32).unwrap();
            RNTupleWriter::new_fields_with_registry(
                Cursor::new(Vec::new()),
                b"events",
                &fields,
                &encoders,
                RNTupleWriteOptions::new(500_000, 2, 5).unwrap(),
            )
            .unwrap()
        };
        let mut limited = make(7);
        let batch = plan
            .reader(0..4, 4, 16_384)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap();
        let error = limited
            .append_columns(&[
                RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::I32(&[0, 1, 2, 3]))),
                RNTupleInput::Streamed(batch.column(&field).unwrap().as_record().unwrap()),
            ])
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidRequest);
        assert_eq!(error.encode_context().unwrap().entries, Some(3..4));
        assert_eq!(limited.entries(), 0);
        assert_eq!(limited.state(), WriterState::Open);
        drop(limited);

        let mut writer = make(8);
        let mut reader = plan.reader(0..9, 3, 16_384).unwrap();
        for batch in reader.batches() {
            let batch = batch.unwrap();
            let rows: Vec<_> = batch.entry_range().map(|row| row as i32).collect();
            writer
                .append_columns(&[
                    RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::I32(&rows))),
                    RNTupleInput::Streamed(batch.column(&field).unwrap().as_record().unwrap()),
                ])
                .unwrap();
        }
        let output = writer.finish().unwrap().destination.into_inner();
        check_readback(&output, SourceBasis::StreamerInfo, &[(name, lorentz)]);
        let variable = if lorentz {
            "FROOT_RNTUPLE_CLONES_P4"
        } else {
            "FROOT_RNTUPLE_CLONES_V3"
        };
        if let Some(path) = std::env::var_os(variable) {
            std::fs::write(path, output).unwrap();
        }
    }
}

fn memberwise_marker(row: usize, reseal: bool) -> Vec<u8> {
    let mut bytes = PRODUCER.to_vec();
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let dataset = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let extent = dataset.cluster_groups()[0].page_list;
    let start = extent.offset as usize;
    let list = &PRODUCER[start..start + extent.stored_bytes as usize];
    let frame_end = |at: usize| {
        at + i64::from_le_bytes(list[at..at + 8].try_into().unwrap()).unsigned_abs() as usize
    };
    let columns = frame_end(16) + 24;
    let first_index = frame_end(columns);
    let byte_column = frame_end(first_index);
    let count =
        u32::from_le_bytes(list[byte_column + 8..byte_column + 12].try_into().unwrap()) as usize;
    let header = byte_column + 12;
    let page = |ordinal: usize| {
        let at = header + ordinal * 16;
        let elements = i32::from_le_bytes(list[at..at + 4].try_into().unwrap());
        let stored = u32::from_le_bytes(list[at + 4..at + 8].try_into().unwrap()) as usize;
        let physical = u64::from_le_bytes(list[at + 8..at + 16].try_into().unwrap()) as usize;
        assert_eq!(elements, -(stored as i32));
        (physical, stored)
    };
    let (first, _) = page(0);
    let framed = u32::from_be_bytes(PRODUCER[first..first + 4].try_into().unwrap());
    let first_value_bytes = (framed & 0x3fff_ffff) as usize + 4;
    // The file's class-body/TObject headers put bit 12 in byte 14 of each value.
    let mut element = if row == 0 { 14 } else { first_value_bytes + 14 };
    for ordinal in 0..count {
        let (physical, stored) = page(ordinal);
        if element < stored {
            let sealed = &mut bytes[physical..physical + stored + 8];
            assert_eq!(sealed[element] & 0x10, 0);
            sealed[element] |= 0x10;
            if reseal {
                let checksum = xxhash_rust::xxh3::xxh3_64(&sealed[..stored]);
                sealed[stored..].copy_from_slice(&checksum.to_le_bytes());
            }
            return bytes;
        }
        element -= stored;
    }
    panic!("fixture marker lies outside the byte column");
}

#[test]
fn memberwise_markers_are_refused_at_binding_and_during_reads() {
    for row in [0, 1] {
        let bytes = memberwise_marker(row, true);
        let file = open(&bytes);
        let keys = file.key_catalog();
        let dataset = file
            .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let field = dataset.schema().field_named(b"p4s").unwrap().unwrap();
        if row == 0 {
            assert_eq!(
                dataset.prepare(&field).err().unwrap().kind,
                froot::ErrorKind::Unsupported
            );
        } else {
            let plan = dataset.prepare(&field).unwrap();
            let mut reader = plan.reader(0..3, 3, 16_384).unwrap();
            let error = reader.try_next_batch().err().unwrap();
            assert_eq!(error.kind, froot::ErrorKind::Unsupported);
            assert_eq!(
                error.context,
                "collection transport differs from prepared layout"
            );
            assert_eq!(reader.next_entry(), 0);
        }
        let unaffected = dataset.schema().field_named(b"v3s").unwrap().unwrap();
        let plan = dataset.prepare(&unaffected).unwrap();
        let batch = plan
            .reader(1..2, 1, 16_384)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap();
        check_row(batch.row(0).unwrap().record(&unaffected).unwrap(), 1, false);
    }
}

#[test]
fn an_explicit_decoder_replacement_owns_collection_binding() {
    use froot::{
        DecodeRequest, DecoderFactory, DecoderRegistry, Error, ErrorKind, PreparedDecoder,
        RegistrationPolicy,
    };
    use std::{cell::Cell, rc::Rc};

    struct Replacement(Cell<usize>);
    impl DecoderFactory for Replacement {
        fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
            assert_eq!(request.source().name(), b"TClonesArray");
            assert_eq!(request.source().version(), 4);
            assert!(request.element_class().is_none());
            self.0.set(self.0.get() + 1);
            Err(request.error(
                ErrorKind::Unsupported,
                "test replacement declines this field",
            ))
        }
    }

    let marked = memberwise_marker(0, true);
    let file = open(&marked);
    let keys = file.key_catalog();
    let replacement = Rc::new(Replacement(Cell::new(0)));
    let mut registry = DecoderRegistry::standard();
    registry
        .register(
            b"TClonesArray",
            4,
            replacement.clone(),
            RegistrationPolicy::Replace,
        )
        .unwrap();
    let dataset = file
        .open_rntuple_with_registry(&keys.key_latest(b"events").unwrap().unwrap(), &registry)
        .unwrap();
    assert_eq!(replacement.0.get(), 2);
    assert!(dataset.schema().field_named(b"p4s").unwrap().is_some());
}

#[test]
fn a_bad_first_clones_page_reports_its_coordinates_without_blocking_other_fields() {
    let damaged = memberwise_marker(0, false);
    let file = open(&damaged);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let dataset = file.open_rntuple(&key).unwrap();
    let field = dataset.schema().field_named(b"p4s").unwrap().unwrap();
    let error = dataset.prepare(&field).err().unwrap();
    assert_eq!(error.kind, froot::ErrorKind::Malformed);
    assert_eq!(error.context, "RNTuple sealed page checksum mismatch");
    let context = error.read_context.unwrap();
    assert_eq!(context.dataset_key_offset, dataset.key_offset());
    assert_eq!(context.field_index, Some(1));
    assert_eq!(context.entries, Some(0..1));

    let unaffected = dataset.schema().field_named(b"v3s").unwrap().unwrap();
    let plan = dataset.prepare(&unaffected).unwrap();
    let batch = plan
        .reader(2..3, 1, 16_384)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    check_row(batch.row(0).unwrap().record(&unaffected).unwrap(), 2, false);
}

#[test]
fn an_io_failure_during_collection_binding_preserves_the_source_cause() {
    use froot::{ErrorKind, io::ByteSource};
    use std::io;

    struct FaultyPage(u64);
    impl ByteSource for FaultyPage {
        fn len(&self) -> u64 {
            PRODUCER.len() as u64
        }

        fn read_exact_at(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
            if (offset..offset + out.len() as u64).contains(&self.0) {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "clone page read failed",
                ));
            }
            MemorySource::new(PRODUCER).read_exact_at(offset, out)
        }
    }

    let changed = memberwise_marker(0, false);
    let position = PRODUCER
        .iter()
        .zip(changed)
        .position(|(good, bad)| *good != bad)
        .unwrap();
    let file = RootFile::from_source(
        FaultyPage(position as u64),
        ReadOptions::with_budget(262_144).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let dataset = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = dataset.schema().field_named(b"p4s").unwrap().unwrap();
    for _ in 0..2 {
        let error = dataset.prepare(&field).err().unwrap();
        assert_eq!(error.kind, ErrorKind::Io);
        let cause = std::error::Error::source(&error)
            .unwrap()
            .downcast_ref::<io::Error>()
            .unwrap();
        assert_eq!(cause.kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(cause.to_string(), "clone page read failed");
    }
}
