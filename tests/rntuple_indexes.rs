use froot::{
    ChoiceValue, Error, ErrorKind, EventBatch, EventMapping, FieldHandle, PrimitiveSlice,
    ReadOptions, RootFile, SequenceColumns, Shape, io::MemorySource,
};
use std::ops::Range;
use xxhash_rust::xxh3::xxh3_64;

const INDEX32: &[u8] = include_bytes!("fixtures/rntuple_indexes/index32.root");
const INDEX64: &[u8] = include_bytes!("fixtures/rntuple_indexes/index64.root");
const SPLIT32: &[u8] = include_bytes!("fixtures/rntuple_indexes/split32.root");
const SPLIT64: &[u8] = include_bytes!("fixtures/rntuple_indexes/split64.root");

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(128_000).unwrap(),
    )
    .unwrap()
}

fn expected_text(entry: u64) -> Vec<u8> {
    if (10..20).contains(&entry) || entry.is_multiple_of(5) {
        Vec::new()
    } else if entry % 5 == 2 {
        vec![b'a', 0, 0xff, entry as u8]
    } else {
        (0..entry % 5 * 13)
            .map(|i| (entry * 11 + i * 71) as u8)
            .collect()
    }
}

struct OuterLength;

impl EventMapping for OuterLength {
    type Binding = FieldHandle;
    type Columns<'a> = SequenceColumns<'a>;
    type View<'a> = usize;

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        Ok(field.clone())
    }

    fn bind_batch<'a>(
        field: &Self::Binding,
        batch: &'a EventBatch,
    ) -> Result<Self::Columns<'a>, Error> {
        batch.column(field)?.as_sequence()
    }

    fn view<'a>(columns: &Self::Columns<'a>, row: usize) -> Self::View<'a> {
        columns.offsets()[row + 1] - columns.offsets()[row]
    }
}

#[test]
fn every_index_encoding_preserves_the_same_collection_values() {
    for (bytes, code, bits) in [
        (INDEX32, 0x0e, 32),
        (INDEX64, 0x0f, 64),
        (SPLIT32, 0x1a, 32),
        (SPLIT64, 0x1b, 64),
    ] {
        let file = open(bytes);
        let keys = file.key_catalog();
        let ntuple = file
            .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let nested = ntuple.schema().field_named(b"nested").unwrap().unwrap();
        assert_eq!(
            nested.shape(),
            Some(Shape::Sequence),
            "index encoding {code:#x}"
        );
        let plan = ntuple.prepare(&nested).unwrap();
        let columns = plan
            .physical_columns()
            .map(|column| (column.type_code, column.bits_on_storage))
            .collect::<Vec<_>>();
        assert_eq!(columns, [(code, bits), (code, bits), (7, 32)]);
        let mapping = plan.prepare_mapping::<OuterLength>().unwrap();
        for cap in [1, 7] {
            let range = 1..29;
            let mut reader = plan.reader(range.clone(), cap, 4096).unwrap();
            let mut next = range.start;
            for batch in reader.batches() {
                let batch = batch.unwrap();
                let typed = batch.view_as(&mapping).unwrap();
                let sequences = batch.column(&nested).unwrap().as_sequence().unwrap();
                for (local, entry) in batch.entry_range().enumerate() {
                    assert_eq!(entry, next);
                    next += 1;
                    let count = if (10..20).contains(&entry) {
                        0
                    } else {
                        entry % 4
                    };
                    let sequence = sequences.row(local).unwrap();
                    assert_eq!(sequence.len(), count as usize);
                    assert_eq!(typed.row(local).unwrap(), count as usize);
                    for j in 0..count {
                        let row = sequence.row(j as usize).unwrap();
                        let child = row.field_named(b"_0").unwrap().unwrap();
                        let inner = row.primitive_sequence(&child).unwrap();
                        let PrimitiveSlice::I32(actual) = inner.values() else {
                            panic!("expected i32 child storage");
                        };
                        let expected: Vec<_> = (0..(entry + j * 2) % 5)
                            .map(|k| (entry * 100 + j * 10 + k) as i32 - 1900)
                            .collect();
                        assert_eq!(actual, expected);
                    }
                }
            }
            assert_eq!(next, range.end);
        }

        let text = ntuple.schema().field_named(b"text").unwrap().unwrap();
        let plan = ntuple.prepare(&text).unwrap();
        assert_eq!(plan.physical_column().type_code, code);
        let mut reader = plan.reader(2..29, 7, 420).unwrap();
        for batch in reader.batches() {
            let batch = batch.unwrap();
            for (local, entry) in batch.entry_range().enumerate() {
                assert_eq!(
                    batch.row(local).unwrap().bytes(&text).unwrap(),
                    expected_text(entry)
                );
            }
        }
        assert_eq!(reader.next_entry(), 29);

        let maybe = ntuple.schema().field_named(b"maybe").unwrap().unwrap();
        let plan = ntuple.prepare(&maybe).unwrap();
        assert_eq!(plan.physical_column().type_code, code);
        let mut reader = plan.reader(1..29, 3, 1024).unwrap();
        for batch in reader.batches() {
            let batch = batch.unwrap();
            for (local, entry) in batch.entry_range().enumerate() {
                let value = batch.row(local).unwrap().choice(&maybe).unwrap();
                if (10..20).contains(&entry) || entry.is_multiple_of(3) {
                    assert!(matches!(value, ChoiceValue::Absent));
                } else {
                    let ChoiceValue::Present {
                        alternative: 0,
                        index,
                        column,
                    } = value
                    else {
                        panic!("expected a present optional");
                    };
                    assert_eq!(column.as_i32().unwrap()[index], entry as i32 * 17 - 100);
                }
            }
        }
        assert_eq!(reader.next_entry(), 29);
    }
}

fn patch_split_page(
    source: &[u8],
    lane: usize,
    page_number: Option<usize>,
    width: usize,
    edit: impl FnOnce(&mut [u8], usize),
) -> Vec<u8> {
    let file = open(source);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let extent = ntuple.cluster_groups()[0].page_list;
    assert_eq!(extent.stored_bytes, extent.decoded_bytes);
    let start = extent.offset as usize;
    let list = &source[start..start + extent.stored_bytes as usize];
    let frame_len =
        |at| i64::from_le_bytes(list[at..at + 8].try_into().unwrap()).unsigned_abs() as usize;
    let mut frame = 16 + frame_len(16) + 2 * 12;
    for _ in 0..lane {
        frame += frame_len(frame);
    }
    let count = u32::from_le_bytes(list[frame + 8..frame + 12].try_into().unwrap()) as usize;
    let page = frame + 12 + 16 * page_number.unwrap_or(count - 1);
    let elements = i32::from_le_bytes(list[page..page + 4].try_into().unwrap());
    assert!(elements < 0);
    let elements = elements.unsigned_abs() as usize;
    let size = u32::from_le_bytes(list[page + 4..page + 8].try_into().unwrap()) as usize;
    assert_eq!(size, elements * width);
    let offset = u64::from_le_bytes(list[page + 8..page + 16].try_into().unwrap()) as usize;
    let mut corrupted = source.to_vec();
    edit(&mut corrupted[offset..offset + size], elements);
    let checksum = xxh3_64(&corrupted[offset..offset + size]);
    corrupted[offset + size..offset + size + 8].copy_from_slice(&checksum.to_le_bytes());
    corrupted
}

fn set_split_word(bytes: &mut [u8], stride: usize, element: usize, value: u64) {
    for (lane, bytes) in bytes.chunks_exact_mut(stride).enumerate() {
        bytes[element] = value.to_le_bytes()[lane];
    }
}

fn assert_unpublished(bytes: &[u8], name: &[u8], entries: Range<u64>, context: &'static str) {
    let file = open(bytes);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(name).unwrap().unwrap();
    let plan = ntuple.prepare(&field).unwrap();
    let start = entries.start;
    let mut reader = plan.reader(entries, 7, 8192).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!((error.kind, error.context), (ErrorKind::Malformed, context));
    assert_eq!(reader.next_entry(), start);
}

#[test]
fn rejects_overflow_in_decoded_split_index_widths() {
    let prefix32 = patch_split_page(SPLIT32, 2, Some(0), 4, |page, stride| {
        assert!(stride >= 4);
        set_split_word(page, stride, 0, u64::from(u32::MAX));
        set_split_word(page, stride, 1, 1);
    });
    assert_unpublished(
        &prefix32,
        b"nested",
        3..4,
        "RNTuple index delta overflows its physical width",
    );
    let terminal64 = patch_split_page(SPLIT64, 0, None, 8, |page, stride| {
        assert_eq!(stride, 2);
        set_split_word(page, stride, 0, u64::MAX);
        set_split_word(page, stride, 1, 1);
    });
    assert_unpublished(
        &terminal64,
        b"text",
        0..1,
        "RNTuple index delta overflows its physical width",
    );
}

#[test]
fn rejects_decreasing_page_anchors_and_inconsistent_child_counts() {
    let decreasing = patch_split_page(SPLIT64, 2, Some(1), 8, |page, stride| {
        set_split_word(page, stride, 0, 0);
    });
    assert_unpublished(
        &decreasing,
        b"nested",
        2..3,
        "RNTuple collection offsets are decreasing or exceed child count",
    );
    let count = patch_split_page(SPLIT64, 2, None, 8, |page, stride| {
        set_split_word(page, stride, stride - 1, 2);
    });
    assert_unpublished(
        &count,
        b"nested",
        0..2,
        "RNTuple page range differs from its cluster element range",
    );
}
