use froot::{
    CountedBranch, CountedTreeWriter, CountedValues, EncodeTarget, EncoderRegistry, ErrorKind,
    MultiFileWriter, PrimitiveSlice, PrimitiveType, ReadOptions, RootFile, StringEncoding,
    WriteCompression, WriteOptions, WriterState, io::MemorySource,
};
use std::io::Cursor;

fn emit_fixture(name: &str, bytes: &[u8]) {
    if let Some(directory) = std::env::var_os("FROOT_WRITER_BUDGET_OUTPUT") {
        std::fs::write(std::path::PathBuf::from(directory).join(name), bytes).unwrap();
    }
}

#[test]
fn splits_a_large_append_at_the_owner_budget_and_finishes_at_the_admitted_limit() {
    check_admitted_append(WriteCompression::Raw, 20_000, "budget-raw.root");
    if cfg!(feature = "zlib") {
        check_admitted_append(
            WriteCompression::Zlib { level: 4 },
            45_000,
            "budget-zlib.root",
        );
    }
}

fn check_admitted_append(compression: WriteCompression, extra: u64, filename: &str) {
    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(3_000_000, 64_000)
            .unwrap()
            .with_compression(compression),
    )
    .unwrap();
    let root = writer.root();
    let events = writer
        .add_scalar_tree(&root, b"events", b"x", PrimitiveType::I32)
        .unwrap();
    let budget = writer.memory_budget();
    let before = budget.snapshot().retained_bytes;
    let mut input: Vec<i32> = (0..32_000).collect();
    budget.set_limit(before).unwrap();
    assert_eq!(
        writer
            .append_scalars(&events, PrimitiveSlice::I32(&input))
            .unwrap_err()
            .kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(writer.state(), WriterState::Open);
    assert_eq!(budget.snapshot().retained_bytes, before);
    budget.set_limit(before + extra).unwrap();
    writer
        .append_scalars(&events, PrimitiveSlice::I32(&input[..3]))
        .unwrap();
    writer
        .append_scalars(&events, PrimitiveSlice::I32(&input[3..]))
        .unwrap();
    input.fill(-1);
    budget.set_limit(budget.snapshot().retained_bytes).unwrap();
    let finished = writer.finish().unwrap();
    assert_eq!(finished.entries(&events).unwrap(), 32_000);
    let bytes = finished.destination.into_inner();
    let file = RootFile::from_source(
        MemorySource::new(&bytes),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let root = file.root_directory();
    let tree = file
        .open_tree(&root.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"x").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..32_000, 512, 16_000).unwrap();
    let mut index = 0;
    while let Some(batch) = reader.try_next_batch().unwrap() {
        for &value in batch.column(plan.field()).unwrap().as_i32().unwrap() {
            assert_eq!(value, index);
            index += 1;
        }
    }
    assert_eq!(index, 32_000);
    emit_fixture(filename, &bytes);
}

#[test]
fn large_string_batches_do_not_retain_a_caller_sized_copy() {
    let mut registry = EncoderRegistry::standard();
    registry
        .register_string(StringEncoding::TString, 1_000_000)
        .unwrap();
    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(1_000_000, 10_000).unwrap(),
    )
    .unwrap();
    let root = writer.root();
    let dataset = writer
        .add_tree(
            &root,
            b"metadata",
            b"text",
            froot::TreeWriteTarget::Record {
                target: EncodeTarget::string(StringEncoding::TString),
                registry: &registry,
            },
        )
        .unwrap();
    let value = [b'q'; 512];
    let strings = vec![value.as_slice(); 512];
    let budget = writer.memory_budget();
    budget
        .set_limit(budget.snapshot().retained_bytes + 48_000)
        .unwrap();
    writer.append_strings(&dataset, &strings).unwrap();
    let output = writer.finish().unwrap();
    assert_eq!(output.entries(&dataset).unwrap(), 512);
    emit_fixture("budget-strings.root", &output.destination.into_inner());
}

#[test]
fn pressure_can_close_a_pending_basket_before_using_shorter_baskets() {
    let mut registry = EncoderRegistry::standard();
    registry
        .register_string(StringEncoding::TString, 4096)
        .unwrap();
    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(1_000_000, 1024).unwrap(),
    )
    .unwrap();
    let dataset = writer
        .add_tree(
            &writer.root(),
            b"events",
            b"text",
            froot::TreeWriteTarget::Record {
                target: EncodeTarget::string(StringEncoding::TString),
                registry: &registry,
            },
        )
        .unwrap();
    writer
        .append_strings(&dataset, &[b"".as_slice(); 200])
        .unwrap();
    let budget = writer.memory_budget();
    budget
        .set_limit(budget.snapshot().retained_bytes + 20_000)
        .unwrap();
    let value = [b'x'; 4096];
    writer
        .append_strings(&dataset, &[value.as_slice(); 8])
        .unwrap();
    budget.set_limit(budget.snapshot().retained_bytes).unwrap();
    let done = writer.finish().unwrap();
    assert_eq!(done.entries(&dataset).unwrap(), 208);
    let bytes = done.destination.into_inner();
    let file = RootFile::from_source(
        MemorySource::new(&bytes),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"text").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(199..208, 1, 10_000).unwrap();
    for row in 199..208 {
        let batch = reader.try_next_batch().unwrap().unwrap();
        let values = batch.column(plan.field()).unwrap().as_bytes().unwrap();
        assert_eq!(
            values.row(0).unwrap(),
            if row == 199 { b"".as_slice() } else { &value }
        );
    }
}

#[test]
fn counted_branches_can_shorten_their_independent_baskets_to_fit() {
    let mut writer = CountedTreeWriter::new(
        Cursor::new(Vec::new()),
        b"counted",
        b"n",
        &[CountedBranch {
            name: b"values",
            primitive: PrimitiveType::I32,
            inner_dimensions: &[],
            basket_entries: 1_024,
        }],
        WriteOptions::new(1_000_000, 512).unwrap(),
    )
    .unwrap();
    let boundary = 200;
    let counts: Vec<i32> = (0..512)
        .map(|row| if row < boundary { 1 } else { 64 })
        .collect();
    let mut offsets = vec![0usize];
    for &count in &counts {
        offsets.push(offsets.last().unwrap() + count as usize);
    }
    let values: Vec<i32> = (0..*offsets.last().unwrap() as i32).collect();
    writer
        .append(
            &counts[..boundary],
            &[CountedValues {
                offsets: &offsets[..=boundary],
                inner_dimensions: &[],
                values: PrimitiveSlice::I32(&values[..offsets[boundary]]),
            }],
        )
        .unwrap();
    let rest: Vec<_> = offsets[boundary..]
        .iter()
        .map(|offset| offset - offsets[boundary])
        .collect();
    let budget = writer.memory_budget();
    budget
        .set_limit(budget.snapshot().retained_bytes + 30_000)
        .unwrap();
    writer
        .append(
            &counts[boundary..],
            &[CountedValues {
                offsets: &rest,
                inner_dimensions: &[],
                values: PrimitiveSlice::I32(&values[offsets[boundary]..]),
            }],
        )
        .unwrap();
    budget.set_limit(budget.snapshot().retained_bytes).unwrap();
    let finished = writer.finish().unwrap();
    assert_eq!(finished.entries, 512);
    emit_fixture("budget-counted.root", &finished.destination.into_inner());
}

#[test]
fn independently_flushing_trees_and_objects_releases_their_payload_budget() {
    let mut registry = EncoderRegistry::standard();
    registry
        .register_string(StringEncoding::TString, 16_384)
        .unwrap();
    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(1_000_000, 10_000).unwrap(),
    )
    .unwrap();
    let root = writer.root();
    let tree = writer
        .add_scalar_tree(&root, b"first", b"x", PrimitiveType::I32)
        .unwrap();
    let other = writer
        .add_scalar_tree(&root, b"second", b"x", PrimitiveType::I32)
        .unwrap();
    let target = EncodeTarget::string(StringEncoding::TString);
    let first = writer
        .add_object(&root, b"first_object", target, &registry)
        .unwrap();
    let second = writer
        .add_object(&root, b"second_object", target, &registry)
        .unwrap();
    let budget = writer.memory_budget();
    writer
        .append_scalars(&tree, PrimitiveSlice::I32(&[17; 4_000]))
        .unwrap();
    writer
        .append_scalars(&other, PrimitiveSlice::I32(&[23; 10]))
        .unwrap();
    let before = budget.snapshot().retained_bytes;
    writer.flush_tree(&tree).unwrap();
    assert_eq!(before - budget.snapshot().retained_bytes, 16_000);
    let empty = writer.flush_object(&first).unwrap_err();
    assert_eq!(empty.kind, ErrorKind::InvalidRequest);
    let payload = [b'r'; 8_192];
    let initial = budget.snapshot().retained_bytes;
    budget.set_limit(initial + 19_000).unwrap();
    writer.write_string(&first, &payload).unwrap();
    assert_eq!(
        writer.write_string(&second, &payload).unwrap_err().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(writer.state(), WriterState::Open);
    writer.flush_object(&first).unwrap();
    let before = budget.snapshot().retained_bytes;
    writer.flush_object(&first).unwrap();
    assert_eq!(budget.snapshot().retained_bytes, before);
    writer.write_string(&second, &payload).unwrap();
    writer.flush_object(&second).unwrap();
    writer
        .append_scalars(&tree, PrimitiveSlice::I32(&[27]))
        .unwrap();
    budget.set_limit(budget.snapshot().retained_bytes).unwrap();
    let finished = writer.finish().unwrap();
    assert_eq!(finished.entries(&tree).unwrap(), 4_001);
    assert_eq!(finished.entries(&other).unwrap(), 10);
    let bytes = finished.destination.into_inner();
    let file = RootFile::from_source(
        MemorySource::new(&bytes),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let root = file.root_directory();
    let registry = froot::DecoderRegistry::standard();
    for name in [b"first_object".as_slice(), b"second_object"] {
        let key = root.key_latest(name).unwrap().unwrap();
        let plan = root.prepare_object(&key, &registry).unwrap();
        let object = root.load_object(&plan).unwrap();
        let record = object.record();
        let field = record.fields().next().unwrap();
        assert_eq!(record.bytes(&field).unwrap(), payload);
    }
    emit_fixture("budget-flush.root", &bytes);
}
