use froot::io::MemorySource;
use froot::{
    DecoderRegistry, EncodeTarget, EncodeTransport, EncoderRegistry, ErrorKind, FileWriter,
    ReadOptions, RootFile, WriteOptions, WriterState,
};
use std::io::Cursor;

const SPARSE: &[u8] = include_bytes!("fixtures/clones_sparse/sparse.root");
const CLONES: EncodeTarget<'_> = EncodeTarget {
    name: b"TClonesArray",
    version: 4,
    transport: EncodeTransport::Objectwise,
};
const VECTOR: EncodeTarget<'_> = EncodeTarget {
    name: b"TLorentzVector",
    version: 4,
    transport: EncodeTransport::Objectwise,
};

fn source() -> RootFile<MemorySource<&'static [u8]>> {
    RootFile::from_source(
        MemorySource::new(SPARSE),
        ReadOptions::with_budget(500_000).unwrap(),
    )
    .unwrap()
}

fn options() -> WriteOptions {
    WriteOptions::new(500_000, 3).unwrap()
}

#[test]
fn standalone_writer_preserves_trailing_and_interior_holes() {
    let source = source();
    let keys = source.key_catalog();
    let key = keys.key_latest(b"p4s").unwrap().unwrap();
    let plan = source
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let value = source.load_object(&plan).unwrap();
    let mut encoders = EncoderRegistry::standard();
    encoders.register_clones(VECTOR, 8, 64).unwrap();
    let mut writer = FileWriter::new_object(
        Cursor::new(Vec::new()),
        b"p4s",
        CLONES,
        &encoders,
        options(),
    )
    .map_err(|error| error.error)
    .unwrap();
    writer.write_object(value.record()).unwrap();
    let output = writer.finish().map_err(|error| error.error).unwrap();
    let file = RootFile::from_source(
        MemorySource::new(output.destination.into_inner()),
        ReadOptions::default(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"p4s").unwrap().unwrap();
    let plan = file
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let object = file.load_object(&plan).unwrap();
    let record = object.record();
    let slots = record
        .sequence(&record.field_named(b"elements").unwrap().unwrap())
        .unwrap();
    assert_eq!(slots.len(), 8);
    assert_eq!(
        (0..8)
            .filter(|&i| slots.optional_row(i).unwrap().is_some())
            .collect::<Vec<_>>(),
        [0, 2]
    );
    let child = slots.optional_row(2).unwrap().unwrap();
    assert_eq!(
        child
            .f64(&child.field_named(b"fE").unwrap().unwrap())
            .unwrap(),
        312.25
    );
}

#[test]
fn missing_children_and_unqualified_transports_leave_the_destination_untouched() {
    let mut encoders = EncoderRegistry::empty();
    encoders.register_clones(VECTOR, 8, 64).unwrap();
    for transport in [
        EncodeTransport::Objectwise,
        EncodeTransport::Memberwise,
        EncodeTransport::Split,
    ] {
        let error = FileWriter::new_object(
            Cursor::new(Vec::new()),
            b"p4s",
            EncodeTarget {
                transport,
                ..CLONES
            },
            &encoders,
            options(),
        )
        .err()
        .unwrap();
        assert_eq!(error.error.kind, ErrorKind::Unsupported);
        assert!(error.destination.into_inner().is_empty());
    }
}

#[test]
fn an_invalid_late_row_does_not_accept_the_prefix_of_an_append() {
    let source = source();
    let keys = source.key_catalog();
    let tree = source
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let plan = tree
        .prepare(&tree.schema().field_named(b"p4s").unwrap().unwrap())
        .unwrap();
    let batch = plan
        .reader(0..4, 4, 50_000)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let input = batch.column(plan.field()).unwrap().as_record().unwrap();
    let mut encoders = EncoderRegistry::standard();
    encoders.register_clones(VECTOR, 4, 64).unwrap();
    let mut writer = FileWriter::new_record_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"p4s",
        CLONES,
        &encoders,
        options(),
    )
    .map_err(|error| error.error)
    .unwrap();
    let baseline = writer.accounting().retained_bytes;
    let error = writer.append_records(input).unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    assert_eq!(error.encode_context().unwrap().entries, Some(3..4));
    assert_eq!(writer.state(), WriterState::Open);
    assert_eq!(writer.accounting().retained_bytes, baseline);
    assert_eq!(
        writer
            .finish()
            .map_err(|error| error.error)
            .unwrap()
            .entries,
        0
    );
}
