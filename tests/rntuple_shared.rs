use froot::{
    ErrorKind, MemoryBudget, ReadOptions, RootFile,
    io::{ByteSource, MemorySource},
};
use std::{cell::RefCell, io, ops::Range};
use xxhash_rust::xxh3::xxh3_64;

const INPUT: &[u8] = include_bytes!("fixtures/rntuple_shared/producer.root");
const LAYOUT: &str = include_str!("fixtures/rntuple_shared/producer.layout");

fn page_location(prefix: &str) -> (u64, u32) {
    let page = LAYOUT
        .lines()
        .find_map(|line| line.strip_prefix(prefix))
        .unwrap();
    let (offset, size) = page.split_once(' ').unwrap();
    (offset.parse().unwrap(), size.parse().unwrap())
}

fn options() -> ReadOptions {
    ReadOptions::with_budget(128_000).unwrap()
}

struct TracedSource {
    bytes: MemorySource<&'static [u8]>,
    reads: RefCell<Vec<Range<u64>>>,
}

impl ByteSource for TracedSource {
    fn len(&self) -> u64 {
        self.bytes.len()
    }

    fn read_exact_at(&self, offset: u64, bytes: &mut [u8]) -> io::Result<()> {
        self.reads
            .borrow_mut()
            .push(offset..offset + bytes.len() as u64);
        self.bytes.read_exact_at(offset, bytes)
    }
}

#[test]
fn merged_physical_pages_are_read_once_and_the_batch_keeps_its_own_charge() {
    let file = RootFile::from_source(
        TracedSource {
            bytes: MemorySource::new(INPUT),
            reads: RefCell::default(),
        },
        options(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let ntuple = file.open_rntuple(&key).unwrap();
    let field = ntuple.schema().field_named(b"shared").unwrap().unwrap();
    let mut members = field.children().unwrap();
    let left = members.next().unwrap();
    let right = members.next().unwrap();
    let plan = ntuple.prepare(&field).unwrap();
    let mut reader = plan.reader(60..68, 8, 4096).unwrap();
    let budget = file.memory_budget();
    let before = budget.snapshot().retained_bytes;
    file.source().reads.borrow_mut().clear();
    let batch = reader.try_next_batch().unwrap().unwrap();
    let (offset, size) = page_location("page 0 0 64 ");
    let range = offset..offset + u64::from(size);
    assert_eq!(
        file.source()
            .reads
            .borrow()
            .iter()
            .filter(|&read| read == &range)
            .count(),
        1
    );
    assert_eq!(batch.entry_range(), 60..68);
    assert!(budget.snapshot().retained_bytes > before);
    drop((reader, plan, members, keys));
    drop(ntuple);
    drop(file);
    for (local, entry) in batch.entry_range().enumerate() {
        let values = batch.row(local).unwrap().record(&field).unwrap();
        assert_eq!(values.i32(&left).unwrap(), 17 - (entry % 64) as i32);
        assert_eq!(values.i32(&right).unwrap(), 17 - (entry % 64) as i32);
    }
    let retained = budget.snapshot().retained_bytes;
    drop(batch);
    assert!(budget.snapshot().retained_bytes < retained);
    drop((left, right, field));
    let controller = MemoryBudget::new(budget.snapshot().limit_bytes).unwrap();
    assert_eq!(
        budget.snapshot().retained_bytes,
        controller.snapshot().retained_bytes
    );
}

#[test]
fn an_unsupported_nested_encoding_blocks_its_owner_and_dependent_alias() {
    let file = RootFile::from_source(MemorySource::new(INPUT), options()).unwrap();
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert!(ntuple.capabilities().read);
    let mixed = ntuple.schema().field_named(b"mixed").unwrap().unwrap();
    assert_eq!(
        ntuple
            .prepare_members(&mixed, &[&[b"_0"]])
            .err()
            .unwrap()
            .kind,
        ErrorKind::Unsupported
    );
    let mixed_alias = ntuple
        .schema()
        .field_named(b"mixed_alias")
        .unwrap()
        .unwrap();
    assert!(
        ntuple
            .projection_source(
                ntuple
                    .fields()
                    .find(|field| field.name == "mixed_alias")
                    .unwrap()
                    .id
            )
            .is_some()
    );
    assert_eq!(
        ntuple.prepare(&mixed_alias).err().unwrap().kind,
        ErrorKind::Unsupported
    );
    for (name, expected) in [(b"event".as_slice(), 1003), (b"shared_alias", 14)] {
        let field = ntuple.schema().field_named(name).unwrap().unwrap();
        let plan = ntuple.prepare(&field).unwrap();
        let batch = plan
            .reader(3..4, 1, 4)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap();
        assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), [expected]);
    }
}

fn patch_page_list(edit: impl FnOnce(&mut [u8])) -> Vec<u8> {
    let file = RootFile::from_source(MemorySource::new(INPUT), options()).unwrap();
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let extent = ntuple.cluster_groups()[0].page_list;
    assert_eq!(extent.stored_bytes, extent.decoded_bytes);
    let mut bytes = INPUT.to_vec();
    let start = extent.offset as usize;
    let length = extent.stored_bytes as usize;
    let (body, seal) = bytes[start..start + length].split_at_mut(length - 8);
    edit(body);
    seal.copy_from_slice(&xxh3_64(body).to_le_bytes());
    bytes
}

fn change_shared_pages(pages: [Option<(i32, u32, u64)>; 4]) -> Vec<u8> {
    let (offset, stored) = page_location("page 0 0 64 ");
    patch_page_list(|list| {
        let mut locator = [0; 16];
        locator[..4].copy_from_slice(&(-64_i32).to_le_bytes());
        locator[4..8].copy_from_slice(&stored.to_le_bytes());
        locator[8..].copy_from_slice(&offset.to_le_bytes());
        let starts = list
            .windows(16)
            .enumerate()
            .filter(|(_, bytes)| *bytes == locator)
            .map(|(start, _)| start)
            .collect::<Vec<_>>();
        assert_eq!(starts.len(), 4);
        for (start, edit) in starts.into_iter().zip(pages) {
            let Some((elements, stored, offset)) = edit else {
                continue;
            };
            list[start..start + 4].copy_from_slice(&elements.to_le_bytes());
            list[start + 4..start + 8].copy_from_slice(&stored.to_le_bytes());
            list[start + 8..start + 16].copy_from_slice(&offset.to_le_bytes());
        }
    })
}

#[test]
fn partly_overlapping_selected_lanes_do_not_publish_a_record() {
    let (offset, stored) = page_location("page 0 0 64 ");
    let (other, _) = page_location("page 4 0 64 ");
    for (pages, context) in [
        // The two unchecked locators agree with each other, but overlap the left lane.
        (
            [(64, stored, offset + 4); 2],
            "partially overlapping RNTuple page locators",
        ),
        (
            [(66, stored + 8, offset), (62, stored - 8, other)],
            "incompatible RNTuple page locators share an extent",
        ),
        (
            [(64, stored + 1, offset), (64, stored, other)],
            "invalid RNTuple sealed page extent",
        ),
    ] {
        let data = change_shared_pages([None, None, Some(pages[0]), Some(pages[1])]);
        let file = RootFile::from_source(MemorySource::new(data), options()).unwrap();
        let keys = file.key_catalog();
        let ntuple = file
            .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let root = ntuple.schema().field_named(b"shared").unwrap().unwrap();
        let plan = ntuple.prepare(&root).unwrap();
        let mut reader = plan.reader(0..1, 1, 4096).unwrap();
        let error = reader.try_next_batch().err().unwrap();
        assert_eq!((error.kind, error.context), (ErrorKind::Malformed, context));
        assert_eq!(reader.next_entry(), 0);
        let only_left = ntuple.prepare_members(&root, &[&[b"_0"]]).unwrap();
        assert!(
            only_left
                .reader(0..1, 1, 4096)
                .unwrap()
                .try_next_batch()
                .unwrap()
                .is_some()
        );
    }
}

#[test]
fn selected_lanes_cannot_hide_a_conflict_in_different_entry_windows() {
    let (offset, stored) = page_location("page 0 0 64 ");
    let (first, _) = page_location("page 4 0 64 ");
    let (second, _) = page_location("page 4 64 64 ");
    let bytes = change_shared_pages([
        None,
        Some((-64, stored, first)),
        Some((-64, stored, second)),
        Some((64, stored, offset + 4)),
    ]);
    let file = RootFile::from_source(MemorySource::new(bytes), options()).unwrap();
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let root = ntuple.schema().field_named(b"shared").unwrap().unwrap();
    let plan = ntuple.prepare(&root).unwrap();
    for start in [0, 64] {
        let mut reader = plan.reader(start..start + 1, 1, 4096).unwrap();
        let error = reader.try_next_batch().err().unwrap();
        assert_eq!(
            (error.kind, error.context),
            (
                ErrorKind::Malformed,
                "partially overlapping RNTuple page locators"
            )
        );
        assert_eq!(reader.next_entry(), start);
    }
}

#[test]
fn required_cluster_structure_blocks_discovery() {
    let bytes = patch_page_list(|list| {
        let count_and_flags = 16 + 12 + 8 + 8;
        assert_eq!(
            u64::from_le_bytes(
                list[count_and_flags..count_and_flags + 8]
                    .try_into()
                    .unwrap()
            ),
            128
        );
        list[count_and_flags + 7] = 1;
    });
    let file = RootFile::from_source(MemorySource::new(bytes), options()).unwrap();
    let keys = file.key_catalog();
    let error = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .err()
        .unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.context, "RNTuple sharded clusters are unsupported");
}
