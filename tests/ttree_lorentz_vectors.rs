use froot::{
    DecoderRegistry, EncodeTarget, EncodeTransport, EncoderRegistry, ErrorKind, FileWriter,
    ReadOptions, RecordView, RootFile, SequenceView, Shape, WriteOptions, io::MemorySource,
};
use std::io::Cursor;

const PRODUCER: &[u8] = include_bytes!("fixtures/ttree_lorentz_vectors/producer.root");
const LENGTHS: [usize; 8] = [0, 2, 1, 0, 3, 1, 0, 2];

fn named(row: RecordView<'_>, name: &[u8]) -> froot::FieldHandle {
    row.field_named(name).unwrap().unwrap()
}

fn verify_sequence(values: SequenceView<'_>, entry: usize) {
    let source = values.source_class().unwrap();
    assert_eq!(
        (source.name(), source.version()),
        (b"TLorentzVector".as_slice(), 4)
    );
    assert_eq!(values.len(), LENGTHS[entry]);
    for index in 0..values.len() {
        let item = values.row(index).unwrap();
        let x = (10 * entry + index) as f64;
        let base = item.record(&named(item, b"TObject")).unwrap();
        let momentum = item.record(&named(item, b"fP")).unwrap();
        let momentum_base = momentum.record(&named(momentum, b"TObject")).unwrap();
        assert_eq!(
            base.u32(&named(base, b"fUniqueID")).unwrap(),
            100 + x as u32
        );
        assert_eq!(
            momentum_base
                .u32(&named(momentum_base, b"fUniqueID"))
                .unwrap(),
            0
        );
        assert_eq!(momentum.f64(&named(momentum, b"fX")).unwrap(), x + 0.25);
        assert_eq!(momentum.f64(&named(momentum, b"fY")).unwrap(), -x - 0.5);
        assert_eq!(momentum.f64(&named(momentum, b"fZ")).unwrap(), x + 1.5);
        assert_eq!(item.f64(&named(item, b"fE")).unwrap(), x + 4.75);
    }
}

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(512_000).unwrap(),
    )
    .unwrap()
}

#[test]
fn reads_root_physics_vectors_as_sequences_of_records() {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    for name in [b"p4_zero".as_slice(), b"p4_default"] {
        let field = tree.schema().field_named(name).unwrap().unwrap();
        assert_eq!(field.shape(), Some(Shape::Sequence));
        let plan = tree.prepare(&field).unwrap();
        assert_eq!(plan.field().element_shape(), Some(Shape::Record));
        assert_eq!(plan.source_class().unwrap().version(), 6);
        let mut reader = plan.reader(0..8, 5, 8192).unwrap();
        let mut next = 0;
        for batch in reader.batches() {
            let batch = batch.unwrap();
            let values = batch.column(plan.field()).unwrap().as_sequence().unwrap();
            for (row, id) in batch.entry_range().enumerate() {
                assert_eq!(id, next);
                verify_sequence(values.row(row).unwrap(), id as usize);
                next += 1;
            }
        }
        assert_eq!(next, 8);
    }
    let key = keys.key_latest(b"vectors").unwrap().unwrap();
    let plan = file
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let object = file.load_object(&plan).unwrap();
    let row = object.record();
    verify_sequence(row.sequence(&named(row, b"values")).unwrap(), 7);
}

#[test]
fn writes_physics_vectors_through_explicit_targets() {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"p4_default").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let target = EncodeTarget::objectwise(b"vector<TLorentzVector>", 6);
    let mut registry = EncoderRegistry::standard();
    registry.register_lorentz_vector(3).unwrap();
    let options = || WriteOptions::new(400_000, 3).unwrap();
    let mut writer = FileWriter::new_record_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"p4",
        target,
        &registry,
        options(),
    )
    .unwrap();
    let element = writer.encoder().unwrap().element_target().unwrap();
    assert_eq!(
        (element.name(), element.version()),
        (b"TLorentzVector".as_slice(), 4)
    );
    assert_eq!(
        writer
            .schema()
            .field_named(b"p4")
            .unwrap()
            .unwrap()
            .element_shape(),
        Some(Shape::Record)
    );
    for batch in plan.reader(0..8, 5, 8192).unwrap().batches() {
        writer
            .append_records(batch.unwrap().record_columns().unwrap())
            .unwrap();
    }
    let bytes = writer.finish().unwrap().destination.into_inner();
    let output = open(&bytes);
    let output_keys = output.key_catalog();
    let tree = output
        .open_tree(&output_keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"p4").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    for batch in plan.reader(0..8, 4, 8192).unwrap().batches() {
        let batch = batch.unwrap();
        let sequences = batch.column(plan.field()).unwrap().as_sequence().unwrap();
        for (row, entry) in batch.entry_range().enumerate() {
            verify_sequence(sequences.row(row).unwrap(), entry as usize);
        }
    }
    let key = keys.key_latest(b"vectors").unwrap().unwrap();
    let plan = file
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let object = file.load_object(&plan).unwrap();
    let mut writer = FileWriter::new_object(
        Cursor::new(Vec::new()),
        b"vectors",
        target,
        &registry,
        options(),
    )
    .unwrap();
    writer.write_object(object.record()).unwrap();
    let object_bytes = writer.finish().unwrap().destination.into_inner();
    let output = open(&object_bytes);
    let keys = output.key_catalog();
    let plan = output
        .prepare_object(
            &keys.key_latest(b"vectors").unwrap().unwrap(),
            &DecoderRegistry::standard(),
        )
        .unwrap();
    let object = output.load_object(&plan).unwrap();
    let row = object.record();
    verify_sequence(row.sequence(&named(row, b"values")).unwrap(), 7);

    if let Some(directory) = std::env::var_os("FROOT_LORENTZ_VECTOR_OUTPUT") {
        let directory = std::path::PathBuf::from(directory);
        std::fs::write(directory.join("tree.root"), bytes).unwrap();
        std::fs::write(directory.join("object.root"), object_bytes).unwrap();
    }
}

#[test]
fn rejects_bad_counts_and_independent_class_versions() {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"vectors").unwrap().unwrap();
    let body = key.offset() as usize + key.key_bytes() as usize;
    assert_eq!(&PRODUCER[body..body + 4], &2u32.to_be_bytes());
    let mut count = PRODUCER.to_vec();
    count[body..body + 4].copy_from_slice(&i32::MAX.to_be_bytes());
    for (bytes, kind, element) in std::iter::once((count, ErrorKind::Malformed, None)).chain(
        [(8, 3u16), (10, 2), (24, 4), (26, 2)]
            .into_iter()
            .map(|(offset, version)| {
                let mut bytes = PRODUCER.to_vec();
                bytes[body + offset..body + offset + 2].copy_from_slice(&version.to_be_bytes());
                (bytes, ErrorKind::Unsupported, Some(0))
            }),
    ) {
        let file = open(&bytes);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"vectors").unwrap().unwrap();
        let plan = file
            .prepare_object(&key, &DecoderRegistry::standard())
            .unwrap();
        let error = file.load_object(&plan).err().unwrap();
        assert_eq!(error.kind, kind, "{error}");
        assert_eq!(error.element_index(), element);
    }
}

#[test]
fn rejects_unregistered_layouts_and_unaccepted_counts() {
    let mut registry = EncoderRegistry::standard();
    let target = EncodeTarget::objectwise(b"vector<TLorentzVector>", 6);
    let make = |target, registry: &EncoderRegistry| {
        FileWriter::new_record_tree(
            Cursor::new(Vec::new()),
            b"events",
            b"p4",
            target,
            registry,
            WriteOptions::new(400_000, 3).unwrap(),
        )
    };
    let failure = make(target, &registry).err().unwrap();
    assert_eq!(failure.error.kind, ErrorKind::Unsupported);
    assert!(failure.destination.get_ref().is_empty());
    assert_eq!(
        registry
            .register_lorentz_vector(usize::MAX)
            .unwrap_err()
            .kind,
        ErrorKind::InvalidRequest
    );
    registry.register_lorentz_vector(2).unwrap();
    let failure = make(
        EncodeTarget {
            transport: EncodeTransport::Memberwise,
            ..target
        },
        &registry,
    )
    .err()
    .unwrap();
    assert_eq!(failure.error.kind, ErrorKind::Unsupported);
    assert!(failure.destination.get_ref().is_empty());

    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let input = tree.schema().field_named(b"p4_zero").unwrap().unwrap();
    let plan = tree.prepare(&input).unwrap();
    let batch = plan
        .reader(3..5, 3, 8192)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let mut writer = make(target, &registry).unwrap();
    let error = writer
        .append_records(batch.record_columns().unwrap())
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    assert_eq!(writer.entries(), 0);
    let valid = plan
        .reader(0..2, 3, 8192)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    writer
        .append_records(valid.record_columns().unwrap())
        .unwrap();
    assert_eq!(writer.finish().unwrap().entries, 2);
}
