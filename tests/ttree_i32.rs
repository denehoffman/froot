use froot::io::ByteSource;
use froot::io::MemorySource;
use froot::{ErrorKind, PrimitiveType, ReadOptions, RootFile, Shape};
use std::{cell::Cell, io, rc::Rc};

struct ControlledSource {
    bytes: &'static [u8],
    fail_from: Rc<Cell<u64>>,
    reads: Rc<Cell<usize>>,
}
impl ByteSource for ControlledSource {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
        self.reads.set(self.reads.get() + 1);
        if offset >= self.fail_from.get() {
            if let Some(first) = dst.first_mut() {
                *first = 0xff;
            }
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "controlled source failure",
            ));
        }
        MemorySource::new(self.bytes).read_exact_at(offset, dst)
    }
}

const EVENTS: &[u8] = include_bytes!("fixtures/ttree_i32/events.root");
const VALUES: &[i32] = &[
    0,
    -1,
    1,
    i32::MIN,
    i32::MAX,
    42,
    -42,
    100,
    -100,
    7,
    8,
    9,
    10,
    11,
    12,
    13,
    14,
    15,
    16,
];

#[test]
fn read_real_i32_baskets_as_retained_batches_with_original_coordinates() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let catalog = file.key_catalog();
    let key = catalog.key_latest(b"events").unwrap().unwrap();
    let tree = file.open_tree(&key).unwrap();
    assert_eq!(tree.entries(), 19);
    assert_eq!(tree.schema().len(), 1);
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    assert!(tree.branch::<i32>("value").is_err());
    assert_eq!(
        tree.branch::<i32>("value.I")
            .unwrap()
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .unwrap(),
        VALUES
    );
    assert_eq!(field.name(), b"value.I");
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..19, 6, 24).unwrap();
    let batches: Vec<_> = reader.batches().collect::<Result<_, _>>().unwrap();
    assert_eq!(
        batches.iter().map(|b| b.entry_range()).collect::<Vec<_>>(),
        vec![0..6, 6..12, 12..18, 18..19]
    );
    drop(reader);
    drop(plan);
    drop(field);
    drop(tree);
    drop(catalog);
    drop(file);
    let actual: Vec<_> = batches
        .iter()
        .flat_map(|b| {
            b.column(b.field())
                .unwrap()
                .as_i32()
                .unwrap()
                .iter()
                .copied()
        })
        .collect();
    assert_eq!(actual, VALUES);
    assert_eq!(batches[1].entry_at(0).unwrap(), 6);
    assert!(batches[1].entry_at(6).is_err());
}

#[test]
fn subranges_read_only_intersecting_baskets() {
    let reads = Rc::new(Cell::new(0));
    let file = RootFile::from_source(
        ControlledSource {
            bytes: EVENTS,
            reads: reads.clone(),
            fail_from: Rc::new(Cell::new(u64::MAX)),
        },
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let tree = file.tree("events").unwrap();
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    // ROOT's fixture inventory gives the three ranges 0..7, 7..14 and 14..19.
    for (range, baskets) in [(0..7, 1), (7..14, 1), (13..15, 2), (18..19, 1), (6..15, 3)] {
        reads.set(0);
        let batch = plan
            .reader(range.clone(), 19, 76)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap();
        assert_eq!(batch.entry_range(), range);
        assert_eq!(
            batch.column(&field).unwrap().as_i32().unwrap(),
            &VALUES[range.start as usize..range.end as usize]
        );
        assert_eq!(reads.get(), baskets);
    }
}

#[test]
fn empty_tree_and_checked_subranges_preserve_schema_and_entry_positions() {
    let file = RootFile::from_source(
        MemorySource::new(include_bytes!("fixtures/ttree_i32/empty.root").as_slice()),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let catalog = file.key_catalog();
    let tree = file
        .open_tree(&catalog.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(tree.name(), b"events");
    assert_eq!(tree.entries(), 0);
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    assert!(
        plan.reader(0..0, 6, 24)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .is_none()
    );
    assert!(plan.reader(0..1, 6, 24).is_err());
    assert!(plan.reader(0..0, 0, 24).is_err());
    assert!(plan.reader(0..0, 6, 3).is_err());

    let full = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let keys = full.key_catalog();
    let tree = full
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let plan = tree
        .prepare(&tree.schema().field_named(b"value.I").unwrap().unwrap())
        .unwrap();
    let batches = plan
        .reader(5..17, 5, 100)
        .unwrap()
        .batches()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(
        batches.iter().map(|b| b.entry_range()).collect::<Vec<_>>(),
        vec![5..10, 10..15, 15..17]
    );
    let actual: Vec<_> = batches
        .iter()
        .flat_map(|b| {
            b.column(b.field())
                .unwrap()
                .as_i32()
                .unwrap()
                .iter()
                .copied()
        })
        .collect();
    assert_eq!(actual, VALUES[5..17]);
}

#[test]
fn exact_schema_handles_reject_foreign_and_unselected_fields_before_io() {
    let file = RootFile::from_source(
        MemorySource::new(include_bytes!("fixtures/ttree_i32/mixed.root").as_slice()),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let tree = file.open_tree(&key).unwrap();
    assert_eq!(tree.schema().len(), 3);
    assert!(tree.schema().field_named(b"value").unwrap().is_none());
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    assert_eq!(field.shape(), Some(Shape::Primitive(PrimitiveType::I32)));
    let unselected = tree.schema().field_named(b"unselected").unwrap().unwrap();
    let fixed = tree.schema().field_named(b"fixed").unwrap().unwrap();
    assert_eq!(
        unselected.shape(),
        Some(Shape::Primitive(PrimitiveType::F32))
    );
    assert_eq!(fixed.shape(), Some(Shape::FixedArray(PrimitiveType::I32)));
    let plan = tree.prepare(&field).unwrap();
    assert_eq!(plan.explain().physical_branch, b"value.I");
    assert_eq!(plan.explain().basket_count, 3);
    assert!(plan.explain().reads_complete_baskets);
    let batch = plan
        .reader(0..19, 19, 76)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), VALUES);
    assert_eq!(
        batch.column(&unselected).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    let other = file.open_tree(&key).unwrap();
    let foreign = other.schema().field_named(b"value.I").unwrap().unwrap();
    assert_eq!(
        tree.prepare(&foreign).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    assert_eq!(
        batch.column(&foreign).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    let foreign_file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    assert_eq!(
        foreign_file.open_tree(&key).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
}

#[test]
fn retained_batches_share_charges_and_pressure_retry_keeps_the_next_entry() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let budget = file.memory_budget();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let tree = file.open_tree(&key).unwrap();
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..19, 6, 24).unwrap();
    let baseline = budget.snapshot().retained_bytes;
    let first = reader.try_next_batch().unwrap().unwrap();
    let live = budget.snapshot().retained_bytes;
    assert!(live > baseline);
    let clone = first.clone();
    assert_eq!(budget.snapshot().retained_bytes, live);
    budget.set_limit(live).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    let context = error.read_context.unwrap();
    assert_eq!(context.dataset_key_offset, key.offset());
    assert_eq!(context.field_index, Some(0));
    assert_eq!(context.entries, Some(6..7));
    assert_eq!(context.accounting.limit_bytes, live);
    assert_eq!(budget.snapshot().retained_bytes, live);
    {
        let mut iterator = reader.batches();
        assert!(iterator.next().unwrap().is_err());
        assert!(iterator.next().is_none());
    }
    drop(first);
    assert_eq!(budget.snapshot().retained_bytes, live);
    drop(clone);
    assert_eq!(budget.snapshot().retained_bytes, baseline);
    budget.set_limit(1_000_000).unwrap();
    let next = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(next.entry_range(), 6..12);
    assert_eq!(
        next.column(&field).unwrap().as_i32().unwrap(),
        &VALUES[6..12]
    );
    drop(reader);
    drop(plan);
    drop(tree);
    drop(keys);
    drop(file);
    budget.set_limit(1).unwrap();
    assert_eq!(
        next.column(&field).unwrap().as_i32().unwrap(),
        &VALUES[6..12]
    );
    let retained = budget.snapshot().retained_bytes;
    drop(next);
    assert!(budget.snapshot().retained_bytes < retained);
}

#[test]
fn failed_batch_publishes_nothing_stops_and_keeps_earlier_views_io_free() {
    let fail_from = Rc::new(Cell::new(u64::MAX));
    let reads = Rc::new(Cell::new(0));
    let source = ControlledSource {
        bytes: EVENTS,
        fail_from: fail_from.clone(),
        reads: reads.clone(),
    };
    let file = RootFile::from_source(source, ReadOptions::with_budget(1_000_000).unwrap()).unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..19, 6, 24).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    let live = file.accounting().retained_bytes;
    fail_from.set(356); // Independent ROOT inventory: second basket.
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Io);
    assert_eq!(error.offset, 356);
    assert_eq!(error.requested_bytes, 104);
    assert_eq!(error.read_context.as_ref().unwrap().entries, Some(6..12));
    use std::error::Error;
    assert_eq!(
        error
            .source()
            .unwrap()
            .downcast_ref::<io::Error>()
            .unwrap()
            .kind(),
        io::ErrorKind::TimedOut
    );
    assert_eq!(file.accounting().retained_bytes, live);
    fail_from.set(u64::MAX);
    assert!(reader.try_next_batch().unwrap().is_none());
    drop(reader);
    drop(plan);
    drop(tree);
    drop(keys);
    drop(file);
    fail_from.set(0);
    let before = reads.get();
    let row = first.row(3).unwrap();
    assert_eq!(row.entry(), 3);
    assert_eq!(row.i32(&field).unwrap(), i32::MIN);
    assert!(first.row(6).is_err());
    assert_eq!(
        first.column(&field).unwrap().as_i32().unwrap(),
        &VALUES[..6]
    );
    assert_eq!(reads.get(), before);
}

#[test]
fn non_send_cursor_reads_the_root_fixture_and_propagates_a_partial_basket_failure() {
    use froot::io::CursorSource;
    use std::error::Error;
    use std::io::{Cursor, Read, Seek, SeekFrom};

    struct ChunkedCursor {
        cursor: Cursor<&'static [u8]>,
        fail_at: Rc<Cell<u64>>,
        failure_position: Rc<Cell<Option<u64>>>,
        interrupt: bool,
    }
    impl Read for ChunkedCursor {
        fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
            let position = self.cursor.position();
            let fail_at = self.fail_at.get();
            if position >= fail_at {
                self.failure_position.set(Some(position));
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "backing cursor timed out",
                ));
            }
            self.interrupt = !self.interrupt;
            if self.interrupt {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let before_failure = usize::try_from(fail_at - position).unwrap_or(usize::MAX);
            let chunk = dst.len().min(7).min(before_failure);
            self.cursor.read(&mut dst[..chunk])
        }
    }
    impl Seek for ChunkedCursor {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.cursor.seek(position)
        }
    }

    let fail_at = Rc::new(Cell::new(u64::MAX));
    let failure_position = Rc::new(Cell::new(None));
    let source = CursorSource::new(ChunkedCursor {
        cursor: Cursor::new(EVENTS),
        fail_at: fail_at.clone(),
        failure_position: failure_position.clone(),
        interrupt: false,
    })
    .unwrap();
    let file = RootFile::from_source(source.clone(), ReadOptions::with_budget(1_000_000).unwrap())
        .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..19, 6, 24).unwrap();
    let mut actual = Vec::new();
    for batch in reader.batches() {
        let batch = batch.unwrap();
        actual.extend_from_slice(batch.column(&field).unwrap().as_i32().unwrap());
    }
    assert_eq!(actual, VALUES);

    let mut reader = plan.reader(0..19, 6, 24).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    let live = file.accounting().retained_bytes;
    let mut magic = [0; 4];
    source.read_exact_at(0, &mut magic).unwrap();
    assert_eq!(&magic, b"root");

    // The independent ROOT inventory puts the second 104-byte basket at 356.
    fail_at.set(356 + 16);
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(failure_position.get(), Some(372));
    assert_eq!(error.kind, ErrorKind::Io);
    assert_eq!(error.offset, 356);
    assert_eq!(error.requested_bytes, 104);
    assert_eq!(error.read_context.as_ref().unwrap().entries, Some(6..12));
    let cause = error.source().unwrap().downcast_ref::<io::Error>().unwrap();
    assert_eq!(cause.kind(), io::ErrorKind::TimedOut);
    assert_eq!(cause.to_string(), "backing cursor timed out");
    assert_eq!(file.accounting().retained_bytes, live);
    assert!(reader.try_next_batch().unwrap().is_none());
    assert_eq!(
        first.column(&field).unwrap().as_i32().unwrap(),
        &VALUES[..6]
    );
}

#[test]
fn a_basket_from_another_directory_is_rejected_without_publication() {
    let mut bytes = EVENTS.to_vec();
    // ROOT inventory: first TBasket at 252, key 1004 parent seek at +26.
    bytes[278..286].copy_from_slice(&0u64.to_be_bytes());
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let plan = tree
        .prepare(&tree.schema().field_named(b"value.I").unwrap().unwrap())
        .unwrap();
    let mut reader = plan.reader(0..19, 6, 24).unwrap();
    let live = file.accounting().retained_bytes;
    let error = reader
        .try_next_batch()
        .err()
        .expect("foreign basket must not publish values");
    assert_eq!(error.kind, ErrorKind::Malformed);
    assert_eq!(file.accounting().retained_bytes, live);
    assert!(reader.try_next_batch().unwrap().is_none());
}

#[test]
fn batch_targets_shrink_under_pressure_and_explicit_limit_raise_can_retry() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..19, 6, 24).unwrap();
    let budget = file.memory_budget();
    let baseline = budget.snapshot().retained_bytes;
    let large = reader.try_next_batch().unwrap().unwrap();
    assert!(large.schema().same_dataset(tree.schema()));
    assert_eq!(large.schema().dataset_name(), b"events");
    let output_charge = budget.snapshot().retained_bytes - baseline;
    drop(large);
    // Admit less than six output values alongside the independently observed
    // first basket's 104 stored bytes. Targets guide sizing; they are not limits.
    budget
        .set_limit(baseline + output_charge + 104 - 12)
        .unwrap();
    let smaller = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(smaller.entry_range().start, 6);
    assert!(smaller.len() < 6);
    assert!(!smaller.is_empty());
    let next_entry = smaller.entry_range().end;
    drop(smaller);
    budget.set_limit(baseline + 1).unwrap();
    assert_eq!(
        reader.try_next_batch().err().unwrap().kind,
        ErrorKind::ResourceLimit
    );
    budget.set_limit(1_000_000).unwrap();
    let retry = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(retry.entry_range().start, next_entry);
    assert_eq!(
        retry.column(&field).unwrap().as_i32().unwrap(),
        &VALUES[next_entry as usize..retry.entry_range().end as usize]
    );
}

#[test]
fn aliased_basket_extents_are_rejected_during_preparation() {
    let mut bytes = EVENTS.to_vec();
    // ROOT-indexed seeks are [252, 356, 460]. Reusing the first extent
    // would otherwise publish the first seven values again for entries 7..14.
    let seeks = 1326;
    assert_eq!(&bytes[seeks + 8..seeks + 16], &356u64.to_be_bytes());
    bytes[seeks + 8..seeks + 16].copy_from_slice(&252u64.to_be_bytes());
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let error = tree
        .prepare(&field)
        .err()
        .expect("aliased basket must not repeat values");
    assert_eq!(error.kind, ErrorKind::Malformed);
}

#[test]
fn retained_schema_keeps_source_metadata_evidence_separate_from_value_shape() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let batch = plan
        .reader(0..1, 1, 4)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    drop(plan);
    drop(tree);
    drop(keys);
    drop(file);
    let dataset_class = batch
        .schema()
        .metadata_classes()
        .find(|c| c.name == b"TTree")
        .unwrap();
    assert_eq!(dataset_class.version, 20);
    assert_eq!(dataset_class.checksum, None);
    let classes: Vec<_> = batch.field().metadata_classes().collect();
    assert!(
        classes
            .iter()
            .any(|c| c.name == b"TBranch" && c.version == 13)
    );
    assert!(
        classes
            .iter()
            .any(|c| c.name == b"TLeafI" && c.version == 1)
    );
    assert!(classes.iter().any(|c| c.name == b"TLeaf" && c.version == 2));
    assert!(classes.iter().any(|c| c.name == b"ROOT::TIOFeatures"
        && c.version == 0
        && c.checksum == Some(0x1aa12f10)));
    // These are storage metadata classes, not an object class invented for i32.
    assert_eq!(field.shape(), Some(Shape::Primitive(PrimitiveType::I32)));
}
