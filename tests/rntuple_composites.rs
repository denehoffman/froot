use froot::{
    ErrorKind, FieldValues, PrimitiveSlice, PrimitiveType, RNTupleFieldTarget, RNTupleInput,
    RNTupleWriteField, RNTupleWriteOptions, RNTupleWriter, ReadOptions, RootFile, ScalarValue,
    Shape, io::MemorySource,
};
use std::{io::Cursor, ops::Range};
use xxhash_rust::xxh3::xxh3_64;

const PRODUCER: &[u8] = include_bytes!("fixtures/rntuple_composites/producer.root");

#[test]
fn reads_native_records_and_separate_nested_sequence_coordinates() {
    check_read(PRODUCER);
}

#[test]
fn everyday_rntuple_batches_keep_nested_fields_aligned_across_clusters() {
    let file = RootFile::from_source(
        MemorySource::new(PRODUCER),
        ReadOptions::with_budget(128_000).unwrap(),
    )
    .unwrap();
    let ntuple = file.rntuple("events").unwrap();
    let selected = ntuple.select(["pair", "nested", "flat"]).unwrap();
    let mut ranges = Vec::new();
    for batch in selected.batches().unwrap() {
        let batch = batch.unwrap();
        let pair = batch.field_column("pair").unwrap().as_record().unwrap();
        let first = pair.field_named(b"_0").unwrap().unwrap();
        let nested = batch.field_column("nested").unwrap().as_sequence().unwrap();
        let flat = batch
            .field_column("flat")
            .unwrap()
            .as_primitive_sequence()
            .unwrap();
        for (row, entry) in batch.entry_range().enumerate() {
            assert_eq!(
                pair.row(row).unwrap().i32(&first).unwrap(),
                entry as i32 * 100 - 700
            );
            let expected_nested = if (5..10).contains(&entry) {
                0
            } else {
                entry % 4
            };
            assert_eq!(nested.row(row).unwrap().len() as u64, expected_nested);
            assert_eq!(flat.row(row).unwrap().len() as u64, entry % 3);
        }
        ranges.push(batch.entry_range());
    }
    assert_eq!(ranges, [0..5, 5..10, 10..15]);
}

fn check_read(source: &[u8]) {
    let file = RootFile::from_source(
        MemorySource::new(source),
        ReadOptions::with_budget(128_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let pair = ntuple.schema().field_named(b"pair").unwrap().unwrap();
    assert_eq!(pair.shape(), Some(Shape::Record));
    let plan = ntuple.prepare(&pair).unwrap();
    assert_eq!(plan.physical_columns().count(), 2);
    let mut reader = plan.reader(0..15, 4, 1024).unwrap();
    for batch in reader.batches() {
        let batch = batch.unwrap();
        let records = batch.column(&pair).unwrap().as_record().unwrap();
        let first = records.field_named(b"_0").unwrap().unwrap();
        let second = records.field_named(b"_1").unwrap().unwrap();
        for (row, entry) in batch.entry_range().enumerate() {
            let (signed, unsigned) = value(entry, 0, 0);
            let view = records.row(row).unwrap();
            assert_eq!(view.scalar(&first).unwrap(), ScalarValue::I32(signed));
            assert_eq!(view.scalar(&second).unwrap(), ScalarValue::U64(unsigned));
        }
    }
    let nested = ntuple.schema().field_named(b"nested").unwrap().unwrap();
    assert_eq!(nested.shape(), Some(Shape::Sequence));
    assert_eq!(nested.element_shape(), Some(Shape::Sequence));
    let plan = ntuple.prepare(&nested).unwrap();
    assert_eq!(plan.physical_columns().count(), 4);
    let mut reader = plan.reader(1..14, 4, 1024).unwrap();
    let mut next = 1;
    for batch in reader.batches() {
        let batch = batch.unwrap();
        let outer = batch.column(&nested).unwrap().as_sequence().unwrap();
        for (local, entry) in batch.entry_range().enumerate() {
            assert_eq!(entry, next);
            next += 1;
            let expected = if (5..10).contains(&entry) {
                0
            } else {
                entry % 4
            };
            let outer = outer.row(local).unwrap();
            assert_eq!(outer.len(), expected as usize);
            for j in 0..expected {
                let row = outer.row(j as usize).unwrap();
                let child = row.field_named(b"_0").unwrap().unwrap();
                let inner = row.sequence(&child).unwrap();
                assert_eq!(inner.len(), ((entry + 2 * j) % 5) as usize);
                for k in 0..inner.len() {
                    let row = inner.row(k).unwrap();
                    let first = row.field_named(b"_0").unwrap().unwrap();
                    let second = row.field_named(b"_1").unwrap().unwrap();
                    let expected = entry * 100 + j * 10 + k as u64;
                    assert_eq!(row.i32(&first).unwrap(), expected as i32 - 700);
                    assert_eq!(
                        row.scalar(&second).unwrap(),
                        ScalarValue::U64((1 << 63) + expected)
                    );
                }
            }
        }
    }
    assert_eq!(next, 14);

    let flat = ntuple.schema().field_named(b"flat").unwrap().unwrap();
    assert_eq!(flat.sequence_primitive(), Some(PrimitiveType::I32));
    assert_eq!(flat.inner_dimensions(), Some([2].as_slice()));
    let plan = ntuple.prepare(&flat).unwrap();
    let mut reader = plan.reader(2..15, 4, 2048).unwrap();
    for batch in reader.batches() {
        let batch = batch.unwrap();
        let columns = batch
            .column(&flat)
            .unwrap()
            .as_primitive_sequence()
            .unwrap();
        for (local, entry) in batch.entry_range().enumerate() {
            let values: Vec<_> = (0..entry % 3)
                .flat_map(|j| {
                    let value = (entry * 10 + j) as i32;
                    [value, -1 - value]
                })
                .collect();
            let PrimitiveSlice::I32(actual) = columns.row(local).unwrap().values() else {
                panic!("expected i32 sequence values");
            };
            assert_eq!(actual, values);
        }
    }
}

fn value(entry: u64, j: u64, k: u64) -> (i32, u64) {
    let number = entry * 100 + j * 10 + k;
    (number as i32 - 700, (1 << 63) + number)
}

fn append(writer: &mut RNTupleWriter<Cursor<Vec<u8>>>, range: Range<u64>, malformed: bool) {
    let mut outer = vec![0];
    let mut inner = vec![0];
    let (mut first, mut second) = (Vec::new(), Vec::new());
    let (mut entry_first, mut entry_second) = (Vec::new(), Vec::new());
    let mut flat_offsets = vec![0];
    let mut flat = Vec::new();
    for entry in range {
        let (signed, unsigned) = value(entry, 0, 0);
        entry_first.push(signed);
        entry_second.push(unsigned);
        for j in 0..entry % 3 {
            let value = (entry * 10 + j) as i32;
            flat.extend([value, -1 - value]);
        }
        flat_offsets.push(flat.len() / 2);
        if !(5..10).contains(&entry) {
            for j in 0..entry % 4 {
                for k in 0..(entry + 2 * j) % 5 {
                    let (signed, unsigned) = value(entry, j, k);
                    first.push(signed);
                    second.push(unsigned);
                }
                inner.push(first.len());
            }
        }
        outer.push(inner.len() - 1);
    }
    if malformed {
        *inner.last_mut().unwrap() += 1;
    }
    let members = [
        RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::I32(&first))),
        RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::U64(&second))),
    ];
    let entry_members = [
        RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::I32(&entry_first))),
        RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::U64(&entry_second))),
    ];
    let sequences = RNTupleInput::Sequence {
        offsets: &inner,
        elements: &RNTupleInput::Record(&members),
    };
    let before = writer.entries();
    let result = writer.append_columns(&[
        RNTupleInput::Record(&entry_members),
        RNTupleInput::Sequence {
            offsets: &outer,
            elements: &sequences,
        },
        RNTupleInput::Sequence {
            offsets: &flat_offsets,
            elements: &RNTupleInput::Native(FieldValues::FixedArray {
                dimensions: &[2],
                values: PrimitiveSlice::I32(&flat),
            }),
        },
    ]);
    if malformed {
        assert_eq!(result.unwrap_err().kind, ErrorKind::InvalidRequest);
        assert_eq!(writer.entries(), before);
    } else {
        result.unwrap();
    }
}

#[test]
fn writes_native_records_and_vectors_with_checked_child_counts() {
    let i32 = RNTupleWriteField::Native(RNTupleFieldTarget {
        name: b"_0",
        primitive: PrimitiveType::I32,
        dimensions: &[],
    });
    let u64 = RNTupleWriteField::Native(RNTupleFieldTarget {
        name: b"_1",
        primitive: PrimitiveType::U64,
        dimensions: &[],
    });
    let pair = RNTupleWriteField::Pair {
        name: b"pair",
        first: &i32,
        second: &u64,
    };
    let inner = RNTupleWriteField::Sequence {
        name: b"_0",
        element: &pair,
    };
    let nested = RNTupleWriteField::Sequence {
        name: b"nested",
        element: &inner,
    };
    let array = RNTupleWriteField::Native(RNTupleFieldTarget {
        name: b"_0",
        primitive: PrimitiveType::I32,
        dimensions: &[2],
    });
    let flat = RNTupleWriteField::Sequence {
        name: b"flat",
        element: &array,
    };
    let mut writer = RNTupleWriter::new_fields(
        Cursor::new(Vec::new()),
        b"events",
        &[pair, nested, flat],
        RNTupleWriteOptions::new(128_000, 2, 5).unwrap(),
    )
    .unwrap();
    assert_eq!(writer.physical_columns().count(), 8);
    append(&mut writer, 0..3, false);
    append(&mut writer, 3..9, true);
    append(&mut writer, 3..9, false);
    append(&mut writer, 9..15, false);
    let output = writer.finish().unwrap().destination.into_inner();
    check_read(&output);
    if let Some(path) = std::env::var_os("FROOT_RNTUPLE_COMPOSITE_OUTPUT") {
        std::fs::write(path, output).unwrap();
    }
}

#[test]
fn rejects_nested_index_corruption_without_publishing_or_poisoning_a_sibling() {
    let options = || ReadOptions::with_budget(128_000).unwrap();
    let file = RootFile::from_source(MemorySource::new(PRODUCER), options()).unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let ntuple = file.open_rntuple(&key).unwrap();
    let extent = ntuple.cluster_groups()[0].page_list;
    assert_eq!(extent.stored_bytes, extent.decoded_bytes);
    let start = extent.offset as usize;
    let list = &PRODUCER[start..start + extent.stored_bytes as usize];
    let frame_len = |offset| {
        i64::from_le_bytes(list[offset..offset + 8].try_into().unwrap()).unsigned_abs() as usize
    };
    let mut index = 16 + frame_len(16) + 2 * 12;
    for _ in 0..2 {
        index += frame_len(index);
    }
    let page = index + 12;
    assert_eq!(
        i32::from_le_bytes(list[page..page + 4].try_into().unwrap()),
        -2
    );
    let size = u32::from_le_bytes(list[page + 4..page + 8].try_into().unwrap()) as usize;
    let offset = u64::from_le_bytes(list[page + 8..page + 16].try_into().unwrap()) as usize;
    let mut changed = PRODUCER.to_vec();
    assert_eq!(&changed[offset..offset + 8], &0u64.to_le_bytes());
    assert_eq!(&changed[offset + 8..offset + 16], &1u64.to_le_bytes());
    changed[offset..offset + 8].copy_from_slice(&2u64.to_le_bytes());
    let checksum = xxh3_64(&changed[offset..offset + size]);
    changed[offset + size..offset + size + 8].copy_from_slice(&checksum.to_le_bytes());

    let file = RootFile::from_source(MemorySource::new(changed), options()).unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let ntuple = file.open_rntuple(&key).unwrap();
    let nested = ntuple.schema().field_named(b"nested").unwrap().unwrap();
    let plan = ntuple.prepare(&nested).unwrap();
    let mut reader = plan.reader(0..2, 2, 8192).unwrap();
    assert_eq!(
        reader.try_next_batch().err().unwrap().kind,
        ErrorKind::Malformed
    );
    assert_eq!(reader.next_entry(), 0);

    let pair = ntuple.schema().field_named(b"pair").unwrap().unwrap();
    let sibling = ntuple.prepare(&pair).unwrap();
    assert_eq!(
        sibling
            .reader(0..2, 2, 8192)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap()
            .entry_range(),
        0..2
    );
}

#[test]
fn retries_nested_read_pressure_and_rejects_unselected_root_fields() {
    let file = RootFile::from_source(
        MemorySource::new(PRODUCER),
        ReadOptions::with_budget(128_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let ntuple = file.open_rntuple(&key).unwrap();
    let nested = ntuple.schema().field_named(b"nested").unwrap().unwrap();
    let plan = ntuple.prepare(&nested).unwrap();
    let mut reader = plan.reader(3..7, 1, 4096).unwrap();
    let budget = file.memory_budget();
    let before = budget.snapshot();
    budget.set_limit(before.retained_bytes).unwrap();
    assert_eq!(
        reader.try_next_batch().err().unwrap().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(reader.next_entry(), 3);
    assert_eq!(budget.snapshot().retained_bytes, before.retained_bytes);
    budget.set_limit(before.limit_bytes).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 3..4);
    let pair = ntuple.schema().field_named(b"pair").unwrap().unwrap();
    let record = batch.record_columns().unwrap();
    assert_eq!(
        record.column(&pair).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    assert_eq!(
        record.row(0).unwrap().record(&pair).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
}
