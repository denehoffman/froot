use froot::{
    Error, ErrorKind, EventBatch, EventMapping, FieldHandle, PrimitiveSlice, ReadOptions, RootFile,
    ScalarValue, SequenceColumns, SequenceView,
    io::{ByteSource, MemorySource},
};
use std::{cell::RefCell, ops::Range};

const INPUT: &[u8] = include_bytes!("fixtures/rntuple_composites/producer.root");
const PRESSURE: &[u8] = include_bytes!("fixtures/rntuple_composites/pressure.root");

fn open<T: AsRef<[u8]>>(bytes: T) -> RootFile<MemorySource<T>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(128_000).unwrap(),
    )
    .unwrap()
}

fn child(field: &FieldHandle, name: &[u8]) -> FieldHandle {
    field
        .children()
        .unwrap()
        .find(|child| child.name() == name)
        .unwrap()
}

struct Nested;

impl EventMapping for Nested {
    type Binding = FieldHandle;
    type Columns<'a> = SequenceColumns<'a>;
    type View<'a> = SequenceView<'a>;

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
        columns.row(row).unwrap()
    }
}

#[test]
fn native_member_selection_preserves_two_axes_and_its_source_coordinates() {
    let file = RootFile::from_source(
        MemorySource::new(INPUT),
        ReadOptions::with_budget(128_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let nested = ntuple.schema().field_named(b"nested").unwrap().unwrap();
    let plan = ntuple.prepare_members(&nested, &[&[b"_0", b"_1"]]).unwrap();
    assert_eq!(
        plan.physical_columns()
            .map(|column| column.id.index())
            .collect::<Vec<_>>(),
        [2, 3, 5]
    );
    let output = plan.field();
    let inner = output.children().unwrap().next().unwrap();
    let unsigned = inner.children().unwrap().next().unwrap();
    assert_eq!(unsigned.name(), b"_1");
    assert_eq!(inner.children().unwrap().len(), 1);
    assert_eq!(plan.source_field_id(&unsigned).unwrap().index(), 7);
    let hidden = nested
        .children()
        .unwrap()
        .next()
        .unwrap()
        .children()
        .unwrap()
        .next()
        .unwrap();
    assert_eq!(
        plan.source_field_id(&hidden).unwrap_err().kind,
        ErrorKind::InvalidHandle
    );
    let mapping = plan.prepare_mapping::<Nested>().unwrap();
    let mut reader = plan.reader(1..14, 4, 8192).unwrap();
    let mut next = 1;
    let mut ranges = Vec::new();
    for batch in reader.batches() {
        let batch = batch.unwrap();
        ranges.push(batch.entry_range());
        assert_eq!(batch.entry_range().start, next);
        next = batch.entry_range().end;
        let dynamic = batch.column(output).unwrap().as_sequence().unwrap();
        let typed = batch.view_as(&mapping).unwrap();
        assert_eq!(
            batch.column(&nested).err().unwrap().kind,
            ErrorKind::InvalidHandle
        );
        for (local, entry) in batch.entry_range().enumerate() {
            let slots = if (5..10).contains(&entry) {
                0
            } else {
                (entry % 4) as usize
            };
            let outer = dynamic.row(local).unwrap();
            let typed_outer = typed.row(local).unwrap();
            assert_eq!(outer.len(), slots);
            assert_eq!(typed_outer.len(), slots);
            for slot in 0..slots {
                let values = outer.row(slot).unwrap().sequence(&inner).unwrap();
                let typed_values = typed_outer.row(slot).unwrap().sequence(&inner).unwrap();
                assert_eq!(values.len(), (entry as usize + 2 * slot) % 5);
                for index in 0..values.len() {
                    let wanted =
                        ScalarValue::U64((1 << 63) + entry * 100 + slot as u64 * 10 + index as u64);
                    assert_eq!(
                        values.row(index).unwrap().scalar(&unsigned).unwrap(),
                        wanted
                    );
                    assert_eq!(
                        typed_values.row(index).unwrap().scalar(&unsigned).unwrap(),
                        wanted
                    );
                    assert!(
                        values
                            .row(index)
                            .unwrap()
                            .field_named(b"_0")
                            .unwrap()
                            .is_none()
                    );
                }
            }
        }
    }
    assert_eq!(next, 14);
    assert_eq!(ranges, [1..5, 5..9, 9..13, 13..14]);
}

struct ObservedSource {
    bytes: MemorySource<&'static [u8]>,
    reads: RefCell<Vec<Range<u64>>>,
}

impl ByteSource for ObservedSource {
    fn len(&self) -> u64 {
        self.bytes.len()
    }

    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> std::io::Result<()> {
        self.reads
            .borrow_mut()
            .push(offset..offset + dst.len() as u64);
        self.bytes.read_exact_at(offset, dst)
    }
}

#[test]
fn reads_only_the_intersecting_leaf_pages_and_required_index_boundaries() {
    let file = RootFile::from_source(
        ObservedSource {
            bytes: MemorySource::new(INPUT),
            reads: RefCell::default(),
        },
        ReadOptions::with_budget(128_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let nested = ntuple.schema().field_named(b"nested").unwrap().unwrap();
    let plan = ntuple.prepare_members(&nested, &[&[b"_0", b"_1"]]).unwrap();
    assert_eq!(
        ntuple
            .prepare_members(&nested, &[&[b"_0._1"]])
            .err()
            .unwrap()
            .kind,
        ErrorKind::InvalidRequest
    );
    let mut reader = plan.reader(1..2, 1, 8192).unwrap();
    let reads = &file.source().reads;
    reads.borrow_mut().clear();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 1..2);

    // ROOT reports the cluster-zero page positions. The outer and inner
    // offsets require both the selected range and their terminal value.
    let mut payload = reads
        .borrow()
        .iter()
        .filter(|read| (1465..1800).contains(&read.start))
        .map(|read| (read.start, read.end))
        .collect::<Vec<_>>();
    payload.sort_unstable();
    payload.dedup();
    let expected = [(1465, 16), (1513, 8), (1529, 16), (1577, 16), (1673, 16)];
    let mut expected = expected
        .into_iter()
        .flat_map(|(at, len)| [(at, at + len), (at + len, at + len + 8)])
        .collect::<Vec<_>>();
    expected.sort_unstable();
    assert_eq!(payload, expected);
}

#[test]
fn an_unselected_page_can_be_corrupt_but_a_required_page_blocks_the_whole_batch() {
    for (damaged, supported) in [(3785, true), (3873, false)] {
        // First cluster-two pages for the two sibling payload columns.
        let mut bytes = INPUT.to_vec();
        bytes[damaged] ^= 1;
        let file = open(bytes);
        let keys = file.key_catalog();
        let ntuple = file
            .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let nested = ntuple.schema().field_named(b"nested").unwrap().unwrap();
        let plan = ntuple.prepare_members(&nested, &[&[b"_0", b"_1"]]).unwrap();
        let mut reader = plan.reader(9..12, 3, 8192).unwrap();
        if supported {
            assert_eq!(
                reader.try_next_batch().unwrap().unwrap().entry_range(),
                9..12
            );
        } else {
            let error = reader.try_next_batch().err().unwrap();
            assert_eq!(error.kind, ErrorKind::Malformed);
            assert_eq!(error.offset, damaged as u64);
            assert_eq!(error.read_context.unwrap().entries, Some(9..12));
            assert_eq!(reader.next_entry(), 9);
            assert!(reader.try_next_batch().unwrap().is_none());
        }
    }
}

#[test]
fn projection_fits_when_a_required_sibling_page_cannot_and_retries_the_same_entry() {
    let file = open(PRESSURE);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let record = ntuple.schema().field_named(b"record").unwrap().unwrap();
    let small = ntuple.prepare_members(&record, &[&[b"_0"]]).unwrap();
    let large = ntuple.prepare_members(&record, &[&[b"_1"]]).unwrap();
    let mut reader = small.reader(18..23, 5, 16_384).unwrap();
    let mut oversized = large.reader(0..1, 1, 16_384).unwrap();
    let mut retained = small.reader(0..40, 1, 16_384).unwrap();
    let budget = file.memory_budget();
    let limit = budget.snapshot().retained_bytes + 12_000;
    budget.set_limit(limit).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 18..23);
    let pair = child(small.field(), b"_0");
    let text = child(&pair, b"_0");
    let flat = child(&pair, b"_1");
    let columns = batch
        .column(small.field())
        .unwrap()
        .as_record()
        .unwrap()
        .column(&pair)
        .unwrap()
        .as_record()
        .unwrap();
    let strings = columns.column(&text).unwrap().as_bytes().unwrap();
    let arrays = columns
        .column(&flat)
        .unwrap()
        .as_primitive_sequence()
        .unwrap();
    assert_eq!(arrays.inner_dimensions(), [2]);
    for (row, entry) in batch.entry_range().enumerate() {
        let expected = [b'a' + entry as u8 % 26, 0, 0xff];
        assert_eq!(
            strings.row(row).unwrap(),
            if entry % 3 == 0 { &[][..] } else { &expected }
        );
        let expected = (0..entry % 3)
            .flat_map(|slot| {
                let value = (entry * 10 + slot) as i32;
                [value, -1 - value]
            })
            .collect::<Vec<_>>();
        assert_eq!(
            arrays.row(row).unwrap().values(),
            PrimitiveSlice::I32(&expected)
        );
    }
    drop(batch);
    let error = oversized.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(error.offset, 1877);
    assert_eq!(error.read_context.unwrap().entries, Some(0..1));
    assert_eq!(oversized.next_entry(), 0);

    let mut pins = Vec::new();
    let blocked = loop {
        let next = retained.next_entry();
        match retained.try_next_batch() {
            Ok(Some(batch)) => pins.push(batch),
            Err(error) => {
                assert_eq!(error.kind, ErrorKind::ResourceLimit);
                assert_eq!(error.read_context.unwrap().entries, Some(next..next + 1));
                break next;
            }
            Ok(None) => panic!("retained batches did not exhaust the owner budget"),
        }
    };
    assert_eq!(retained.next_entry(), blocked);
    assert!(blocked > 0);
    drop(pins);
    assert_eq!(
        retained.try_next_batch().unwrap().unwrap().entry_range(),
        blocked..blocked + 1
    );
    assert_eq!(budget.snapshot().limit_bytes, limit);

    budget.set_limit(128_000).unwrap();
    let batch = oversized.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 0..1);
    let field = child(large.field(), b"_1");
    let values = batch
        .column(large.field())
        .unwrap()
        .as_record()
        .unwrap()
        .column(&field)
        .unwrap()
        .as_primitive_sequence()
        .unwrap();
    assert_eq!(values.row(0).unwrap().values().len(), 144);
}
