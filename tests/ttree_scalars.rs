use std::io::Cursor;

use froot::io::{ByteSource, MemorySource};
use froot::{
    ErrorKind, FileWriter, MemoryBudget, MultiFileWriter, PrimitiveSlice, ReadOptions, RootFile,
    ScalarValue, Shape, WriteOptions,
};

const EVENTS: &[u8] = include_bytes!("fixtures/ttree_scalars/events.root");
const SCALARS: &[(&[u8], PrimitiveSlice<'static>)] = &[
    (
        b"boolean",
        PrimitiveSlice::Bool(&[false, true, false, true, false, true, false]),
    ),
    (
        b"i8",
        PrimitiveSlice::I8(&[i8::MIN, i8::MAX, 0, 1, i8::MAX - 1, 42, i8::MIN + 1]),
    ),
    (
        b"u8",
        PrimitiveSlice::U8(&[0, u8::MAX, 0, 1, u8::MAX - 1, 42, 1]),
    ),
    (
        b"i16",
        PrimitiveSlice::I16(&[i16::MIN, i16::MAX, 0, 1, i16::MAX - 1, 42, i16::MIN + 1]),
    ),
    (
        b"u16",
        PrimitiveSlice::U16(&[0, u16::MAX, 0, 1, u16::MAX - 1, 42, 1]),
    ),
    (
        b"i32",
        PrimitiveSlice::I32(&[i32::MIN, i32::MAX, 0, 1, i32::MAX - 1, 42, i32::MIN + 1]),
    ),
    (
        b"u32",
        PrimitiveSlice::U32(&[0, u32::MAX, 0, 1, u32::MAX - 1, 42, 1]),
    ),
    (
        b"i64",
        PrimitiveSlice::I64(&[i64::MIN, i64::MAX, 0, 1, i64::MAX - 1, 42, i64::MIN + 1]),
    ),
    (
        b"u64",
        PrimitiveSlice::U64(&[0, u64::MAX, 0, 1, u64::MAX - 1, 42, 1]),
    ),
    (
        b"f32",
        PrimitiveSlice::F32(&[
            0.0,
            -0.0,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::from_bits(0x7fc12345),
            f32::from_bits(0xffc54321),
            1.25,
        ]),
    ),
    (
        b"f64",
        PrimitiveSlice::F64(&[
            0.0,
            -0.0,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::from_bits(0x7ff8123456789abc),
            f64::from_bits(0xfff8abcd12345678),
            1.25,
        ]),
    ),
];

fn assert_scalar(actual: ScalarValue, expected: ScalarValue) {
    match (actual, expected) {
        (ScalarValue::F32(actual), ScalarValue::F32(expected)) => {
            assert_eq!(actual.to_bits(), expected.to_bits())
        }
        (ScalarValue::F64(actual), ScalarValue::F64(expected)) => {
            assert_eq!(actual.to_bits(), expected.to_bits())
        }
        (actual, expected) => assert_eq!(actual, expected),
    }
}

fn assert_lazy_scalars<S: ByteSource>(file: &RootFile<S>) {
    struct Native(ScalarValue);
    impl froot::TreeValue for Native {
        fn from_scalar(value: ScalarValue) -> Result<Self, froot::Error> {
            Ok(Self(value))
        }
    }
    let tree = file.tree("events").unwrap();
    for (i, row) in tree.lazy_rows().unwrap().enumerate() {
        let row = row.unwrap();
        for &(name, expected) in SCALARS {
            assert_scalar(row.get::<Native>(name).unwrap().0, expected.get(i).unwrap());
        }
    }
}

fn assert_branch<S: ByteSource>(file: &RootFile<S>, name: &[u8], expected: PrimitiveSlice<'_>) {
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(name).unwrap().unwrap();
    assert_eq!(field.shape(), Some(Shape::Primitive(expected.kind())));
    let plan = tree.prepare(&field).unwrap();
    for (start, cap) in [(0, 4), (1, 2)] {
        let mut reader = plan
            .reader(start..7, cap, 3 * expected.kind().width())
            .unwrap();
        let mut seen = start;
        for result in reader.batches() {
            let batch = result.unwrap();
            let column = batch.column(plan.field()).unwrap();
            let native = column.as_primitive().unwrap();
            assert_eq!(native.kind(), expected.kind());
            assert_eq!(native.len(), batch.len());
            for row in 0..batch.len() {
                let entry = batch.entry_at(row).unwrap();
                assert_eq!(entry, seen);
                seen += 1;
                let expected = expected.get(entry as usize).unwrap();
                assert_scalar(native.get(row).unwrap(), expected);
                assert_scalar(
                    batch.row(row).unwrap().scalar(plan.field()).unwrap(),
                    expected,
                );
            }
        }
        assert_eq!(seen, 7);
    }
}

#[test]
fn reads_exact_scalar_widths_and_float_bits_from_pinned_root() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    for &(name, expected) in SCALARS {
        assert_branch(&file, name, expected);
    }
    assert_lazy_scalars(&file);
}

#[test]
fn scalar_columns_preserve_exact_bits_across_baskets() {
    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(800_000, 3).unwrap(),
    )
    .unwrap();
    let branches: Vec<_> = SCALARS
        .iter()
        .map(|&(name, values)| (name, values.kind()))
        .collect();
    let columns: Vec<_> = SCALARS.iter().map(|&(_, values)| values).collect();
    let tree = writer
        .add_scalar_columns_tree(&writer.root(), b"events", &branches)
        .unwrap();
    writer.append_scalar_columns(&tree, &columns).unwrap();
    let bytes = writer.finish().unwrap().destination.into_inner();
    let file = RootFile::from_source(
        MemorySource::new(&bytes),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    for &(name, expected) in SCALARS {
        assert_branch(&file, name, expected);
    }
    assert_lazy_scalars(&file);
}

#[test]
fn every_scalar_writer_emits_the_declared_type_and_rejects_implicit_conversion() {
    let output = std::env::var_os("FROOT_SCALAR_FIXTURE_OUTPUT");
    for &(name, values) in SCALARS {
        let mut writer = FileWriter::new_scalar_tree(
            Cursor::new(Vec::new()),
            b"events",
            name,
            values.kind(),
            WriteOptions::new(800_000, 2).unwrap(),
        )
        .unwrap();
        let target = writer.schema().field_named(name).unwrap().unwrap();
        assert_eq!(target.shape(), Some(Shape::Primitive(values.kind())));
        let mismatch = match values {
            PrimitiveSlice::I32(_) => PrimitiveSlice::U32(&[7]),
            PrimitiveSlice::Bool(_) => PrimitiveSlice::U8(&[1]),
            _ => PrimitiveSlice::I32(&[7]),
        };
        let before = writer.accounting().retained_bytes;
        assert_eq!(
            writer.append_scalars(mismatch).unwrap_err().kind,
            ErrorKind::InvalidRequest
        );
        assert_eq!(writer.entries(), 0);
        assert_eq!(writer.accounting().retained_bytes, before);
        writer.append_scalars(values).unwrap();
        assert_eq!(writer.entries(), 7);
        let bytes = writer.finish().unwrap().destination.into_inner();
        if let Some(directory) = &output {
            let name = std::str::from_utf8(name).unwrap();
            std::fs::write(
                std::path::Path::new(directory).join(format!("{name}.root")),
                &bytes,
            )
            .unwrap();
        }
        let file = RootFile::from_source(
            MemorySource::new(bytes),
            ReadOptions::with_budget(800_000).unwrap(),
        )
        .unwrap();
        assert_branch(&file, name, values);
    }
}

#[test]
fn a_wide_native_batch_keeps_its_charge_and_values_after_reader_drop() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"u64").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..7, 7, 56).unwrap();
    let budget = file.memory_budget();
    let baseline = budget.snapshot().retained_bytes;
    budget.set_limit(baseline + 1).unwrap();
    assert_eq!(
        reader.try_next_batch().err().unwrap().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(budget.snapshot().retained_bytes, baseline);
    budget.set_limit(800_000).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 0..7);
    drop(reader);
    drop(plan);
    drop(tree);
    drop(keys);
    drop(file);
    let values = batch.column(&field).unwrap().as_u64().unwrap();
    assert_eq!(values, [0, u64::MAX, 0, 1, u64::MAX - 1, 42, 1]);
    assert!(budget.snapshot().retained_bytes >= std::mem::size_of_val(values) as u64);
    drop(field);
    drop(batch);
    let controller_only = MemoryBudget::new(800_000)
        .unwrap()
        .snapshot()
        .retained_bytes;
    assert_eq!(budget.snapshot().retained_bytes, controller_only);
}

#[test]
fn an_invalid_boolean_reports_the_original_entry_without_publishing_a_partial_batch() {
    let mut bytes = EVENTS.to_vec();
    bytes[1275] = 2; // Entry 3 in the pinned producer manifest.
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let mut lazy = tree.lazy_rows().unwrap();
    let bad_row = lazy.nth(3).unwrap().unwrap();
    let err = bad_row.get::<bool>("boolean").unwrap_err();
    assert_eq!(err.kind, ErrorKind::Malformed);
    assert_eq!(err.offset, 1275);
    assert_eq!(err.field_name(), Some(b"boolean".as_slice()));
    assert_eq!(err.read_context.unwrap().entries, Some(3..4));
    let next = lazy.next().unwrap().unwrap();
    assert!(!next.get::<bool>("boolean").unwrap());

    let field = tree.schema().field_named(b"boolean").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..7, 3, 3).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    let baseline = file.accounting().retained_bytes;
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Malformed);
    assert_eq!(error.read_context.unwrap().entries, Some(3..4));
    assert_eq!(file.accounting().retained_bytes, baseline);
    assert!(reader.try_next_batch().unwrap().is_none());
    assert_eq!(
        first.column(&field).unwrap().as_bool().unwrap(),
        [false, true, false]
    );
}
