use froot::{
    CancellationToken, ErrorKind, ParallelOptions, PrimitiveType, RNTupleEnvelopeExtent,
    ReadOptions, RootFile, Shape,
    io::{ByteSource, MemorySource},
};
use std::{
    cell::RefCell,
    io,
    ops::Range,
    sync::{Condvar, Mutex},
    thread,
    time::Duration,
};
use xxhash_rust::xxh3::xxh3_64;

const CHECKSUMMED: &[u8] = include_bytes!("fixtures/rntuple_i32/checksummed.root");
const UNCHECKED: &[u8] = include_bytes!("fixtures/rntuple_i32/unchecked.root");
const CHECKSUMMED_PAGES: &str = include_str!("fixtures/rntuple_i32/checksummed.pages");
const UNCHECKED_PAGES: &str = include_str!("fixtures/rntuple_i32/unchecked.pages");

struct ObservedPage {
    cluster: u64,
    column: u64,
    first: u64,
    elements: u64,
    offset: u64,
    stored: u64,
    checksum_bytes: u64,
}

impl ObservedPage {
    fn bytes(&self) -> Range<u64> {
        self.offset..self.offset + self.stored + self.checksum_bytes
    }
}

fn observed_pages(inventory: &str) -> impl Iterator<Item = ObservedPage> + '_ {
    inventory.lines().map(|line| {
        let mut columns = line
            .split_whitespace()
            .map(|item| item.parse::<u64>().unwrap());
        ObservedPage {
            cluster: columns.next().unwrap(),
            column: columns.next().unwrap(),
            first: columns.next().unwrap(),
            elements: columns.next().unwrap(),
            offset: columns.next().unwrap(),
            stored: columns.next().unwrap(),
            checksum_bytes: columns.next().unwrap() * 8,
        }
    })
}

fn open<S: ByteSource>(source: S) -> RootFile<S> {
    RootFile::from_source(source, ReadOptions::with_budget(64_000).unwrap()).unwrap()
}

fn expected(entry: u64) -> i32 {
    if entry.is_multiple_of(17) {
        i32::MIN
    } else if entry.is_multiple_of(19) {
        i32::MAX
    } else {
        entry as i32 * 101 - 9010
    }
}

#[test]
fn reads_signed_i32_through_shared_batches_across_pages_clusters_and_groups() {
    for bytes in [CHECKSUMMED, UNCHECKED] {
        let file = open(MemorySource::new(bytes));
        let keys = file.key_catalog();
        let ntuple = file
            .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        assert!(ntuple.capabilities().read);
        let field = ntuple.schema().field_named(b"event").unwrap().unwrap();
        assert_eq!(field.shape(), Some(Shape::Primitive(PrimitiveType::I32)));
        let prepared = ntuple.prepare(&field).unwrap();
        let mut reader = prepared.reader(13..161, 96, 320).unwrap();
        let first = reader.try_next_batch().unwrap().unwrap();
        let last = reader.try_next_batch().unwrap().unwrap();
        assert!(reader.try_next_batch().unwrap().is_none());
        assert_eq!(reader.next_entry(), 161);
        let end = ntuple.entries();
        let final_page = prepared
            .reader(end - 4..end, 4, 16)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap();
        drop(reader);
        drop(ntuple);
        drop(file);
        assert_eq!(first.entry_range(), 13..93);
        assert_eq!(last.entry_range(), 93..161);
        for batch in [first, last, final_page] {
            let values = batch.column(&field).unwrap().as_i32().unwrap();
            assert!(values.iter().copied().eq(batch.entry_range().map(expected)));
        }
    }
}

struct GatedPages {
    offsets: [u64; 2],
    caller: thread::ThreadId,
    trace: Mutex<FetchTrace>,
    ready: Condvar,
    reorder: bool,
    fail: bool,
    cancel: Option<CancellationToken>,
}

#[derive(Default)]
struct FetchTrace {
    first_started: bool,
    completed: Vec<u64>,
}

impl GatedPages {
    fn new(first_page: usize) -> Self {
        let offsets = observed_pages(CHECKSUMMED_PAGES)
            .filter(|page| page.column == 0)
            .skip(first_page)
            .map(|page| page.offset);
        let mut offsets = offsets.take(2);
        Self {
            offsets: [offsets.next().unwrap(), offsets.next().unwrap()],
            caller: thread::current().id(),
            trace: Mutex::default(),
            ready: Condvar::new(),
            reorder: true,
            fail: false,
            cancel: None,
        }
    }
}

impl ByteSource for GatedPages {
    fn len(&self) -> u64 {
        CHECKSUMMED.len() as u64
    }

    fn read_exact_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
        let source = MemorySource::new(CHECKSUMMED);
        if !self.offsets.contains(&offset) {
            return source.read_exact_at(offset, buffer);
        }

        assert_eq!(thread::current().id() != self.caller, self.reorder);
        let mut trace = self.trace.lock().unwrap();
        let first = offset == self.offsets[0];
        if self.reorder {
            if first {
                trace.first_started = true;
                self.ready.notify_all();
            }
            let (guard, timeout) = self
                .ready
                .wait_timeout_while(trace, Duration::from_secs(3), |trace| {
                    if first {
                        trace.completed.is_empty()
                    } else {
                        !trace.first_started
                    }
                })
                .unwrap();
            assert!(
                !timeout.timed_out(),
                "the other page did not run concurrently"
            );
            trace = guard;
        }
        source.read_exact_at(offset, buffer)?;
        trace.completed.push(offset);
        self.ready.notify_all();
        if !first && let Some(token) = &self.cancel {
            token.cancel();
        }
        if self.fail {
            if !first {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            buffer[0] ^= 1;
        }
        Ok(())
    }
}

#[test]
fn a_small_worker_or_byte_limit_uses_sequential_page_reads() {
    for options in [
        ParallelOptions::new(1, 8192).unwrap(),
        ParallelOptions::new(8, 1).unwrap(),
    ] {
        let mut source = GatedPages::new(0);
        source.reorder = false;
        let file = open(source);
        let keys = file.key_catalog();
        let ntuple = file
            .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let field = ntuple.schema().field_named(b"event").unwrap().unwrap();
        let mut reader = ntuple
            .prepare(&field)
            .unwrap()
            .parallel_reader(0..37, 37, 148, options)
            .unwrap();
        let batch = reader.try_next_batch().unwrap().unwrap();
        assert_eq!(batch.entry_range(), 0..37);
        assert_eq!(
            file.source().trace.lock().unwrap().completed,
            file.source().offsets
        );
    }
}

#[test]
fn parallel_pages_publish_in_order_after_out_of_order_reads() {
    let file = open(GatedPages::new(0));
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"event").unwrap().unwrap();
    let plan = ntuple.prepare(&field).unwrap();
    let options = ParallelOptions::new(2, 8192).unwrap();
    let mut reader = plan.parallel_reader(0..37, 37, 148, options).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 0..37);
    assert!(
        batch
            .column(&field)
            .unwrap()
            .as_i32()
            .unwrap()
            .iter()
            .copied()
            .eq((0..37).map(expected))
    );
    let [first, second] = file.source().offsets;
    assert_eq!(
        file.source().trace.lock().unwrap().completed,
        [second, first]
    );
}

#[test]
fn failed_or_cancelled_page_waves_release_unpublished_work() {
    for cancel in [false, true] {
        let token = CancellationToken::new();
        let mut source = GatedPages::new(1);
        source.fail = !cancel;
        source.cancel = cancel.then(|| token.clone());
        let options = ReadOptions::with_budget(64_000)
            .unwrap()
            .with_cancellation(token);
        let file = RootFile::from_source(source, options).unwrap();
        let keys = file.key_catalog();
        let ntuple = file
            .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let field = ntuple.schema().field_named(b"event").unwrap().unwrap();
        let plan = ntuple.prepare(&field).unwrap();
        let options = ParallelOptions::new(2, 8192).unwrap();
        let mut reader = plan.parallel_reader(0..64, 32, 128, options).unwrap();
        let previous = reader.try_next_batch().unwrap().unwrap();
        let retained = file.accounting().retained_bytes;
        let [first, second] = file.source().offsets;
        let error = reader.try_next_batch().err().unwrap();
        if cancel {
            assert_eq!(error.kind, ErrorKind::Cancelled);
        } else {
            assert_eq!(error.kind, ErrorKind::Malformed);
            assert_eq!(error.offset, first);
        }
        assert_eq!(error.read_context.unwrap().entries, Some(32..64));
        assert_eq!(
            file.source().trace.lock().unwrap().completed,
            [second, first]
        );
        assert_eq!(reader.next_entry(), 32);
        assert!(reader.try_next_batch().unwrap().is_none());
        assert_eq!(file.accounting().retained_bytes, retained);
        assert_eq!(
            previous.column(&field).unwrap().as_i32().unwrap()[0],
            i32::MIN
        );
    }
}

struct ObservedSource<'a> {
    bytes: MemorySource<&'a [u8]>,
    reads: RefCell<Vec<Range<u64>>>,
}

impl ByteSource for ObservedSource<'_> {
    fn len(&self) -> u64 {
        self.bytes.len()
    }

    fn read_exact_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
        self.reads
            .borrow_mut()
            .push(offset..offset + buffer.len() as u64);
        self.bytes.read_exact_at(offset, buffer)
    }
}

fn scan_input(compression: froot::WriteCompression) -> Vec<u8> {
    use froot::{RNTupleWriteOptions, RNTupleWriter};
    let options = RNTupleWriteOptions::new(4_000_000, 2500, 5500)
        .unwrap()
        .with_compression(compression);
    let mut writer =
        RNTupleWriter::new(io::Cursor::new(Vec::new()), b"events", b"x", options).unwrap();
    let values: Vec<i32> = (0..11_000).map(|i| i % 83 - 41).collect();
    writer.append(&values).unwrap();
    writer.finish().unwrap().destination.into_inner()
}

#[test]
fn automatic_scans_read_each_page_and_cluster_index_once() {
    for compression in [
        froot::WriteCompression::Raw,
        #[cfg(feature = "zlib")]
        froot::WriteCompression::Zlib { level: 4 },
    ] {
        let bytes = scan_input(compression);
        let file = RootFile::from_source(
            ObservedSource {
                bytes: MemorySource::new(&bytes),
                reads: RefCell::default(),
            },
            ReadOptions::with_budget(2_000_000).unwrap(),
        )
        .unwrap();
        let ntuple = file.rntuple("events").unwrap();
        let baseline = file.accounting().retained_bytes;
        file.source().reads.borrow_mut().clear();
        let mut batches = ntuple.field::<i32>("x").unwrap().batches().unwrap();
        let reader_bytes = file.accounting().retained_bytes;
        let mut next = 0;
        for group in 0..11 {
            let batch = batches.next().unwrap().unwrap();
            assert_eq!(batch.entry_range(), next..((group + 1) * 1024).min(11_000));
            for &value in batch.as_slice() {
                assert_eq!(value, (next % 83) as i32 - 41);
                next += 1;
            }
        }
        assert_eq!(next, ntuple.entries());
        assert_eq!(file.accounting().retained_bytes, reader_bytes);
        assert!(batches.next().is_none());
        assert_eq!(file.accounting().retained_bytes, baseline);
        // Two clusters, each with one page list, three payloads and three checksums.
        let reads = file.source().reads.borrow();
        assert_eq!(reads.len(), 2 * (1 + 3 * 2));
        for (i, read) in reads.iter().enumerate() {
            assert!(!reads[..i].contains(read), "repeated range {read:?}");
        }
    }
}

#[test]
fn a_page_larger_than_the_scan_cache_is_read_on_demand() {
    use froot::{RNTupleWriteOptions, RNTupleWriter};
    let entries = (1 << 18) + 1;
    let options = RNTupleWriteOptions::new(4_000_000, entries, entries).unwrap();
    let mut writer =
        RNTupleWriter::new(io::Cursor::new(Vec::new()), b"events", b"x", options).unwrap();
    writer.append(&vec![42; entries]).unwrap();
    let bytes = writer.finish().unwrap().destination.into_inner();
    let file = RootFile::from_source(
        ObservedSource {
            bytes: MemorySource::new(&bytes),
            reads: RefCell::default(),
        },
        ReadOptions::with_budget(2_000_000).unwrap(),
    )
    .unwrap();
    let ntuple = file.rntuple("events").unwrap();
    let mut batches = ntuple.field::<i32>("x").unwrap().batches().unwrap();
    let start = file.accounting().retained_bytes;
    file.source().reads.borrow_mut().clear();
    for _ in 0..2 {
        assert_eq!(batches.next().unwrap().unwrap().as_slice(), &[42; 1024]);
        assert!(file.accounting().retained_bytes <= start + (1 << 20));
    }
    let reads = file.source().reads.borrow();
    assert_eq!(
        reads
            .iter()
            .filter(|r| r.end - r.start == entries as u64 * 4)
            .count(),
        2
    );
}

#[test]
fn cancellation_releases_a_cached_page_and_preserves_published_rows() {
    let token = CancellationToken::new();
    let options = ReadOptions::with_budget(64_000)
        .unwrap()
        .with_cancellation(token.clone());
    let file = RootFile::from_source(
        MemorySource::new(scan_input(froot::WriteCompression::Raw)),
        options,
    )
    .unwrap();
    let ntuple = file.rntuple("events").unwrap();
    let baseline = file.accounting().retained_bytes;
    let mut batches = ntuple.field::<i32>("x").unwrap().batches().unwrap();
    let first = batches.next().unwrap().unwrap();
    token.cancel();
    let error = batches.next().unwrap().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Cancelled);
    assert!(batches.next().is_none());
    assert_eq!(first.as_slice()[0], -41);
    drop(first);
    assert_eq!(file.accounting().retained_bytes, baseline);
}

#[test]
fn reads_complete_intersecting_pages_without_fetching_unselected_data() {
    let file = open(ObservedSource {
        bytes: MemorySource::new(CHECKSUMMED),
        reads: RefCell::default(),
    });
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"event").unwrap().unwrap();
    let mut reader = ntuple
        .prepare(&field)
        .unwrap()
        .reader(35..40, 32, 128)
        .unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 35..40);
    assert!(
        batch
            .column(&field)
            .unwrap()
            .as_i32()
            .unwrap()
            .iter()
            .copied()
            .eq((35..40).map(expected))
    );
    let reads = file.source().reads.borrow();
    for page in observed_pages(CHECKSUMMED_PAGES) {
        let sealed = page.bytes();
        let fetched = reads
            .iter()
            .filter(|read| read.start < sealed.end && sealed.start < read.end)
            .collect::<Vec<_>>();
        if page.column == 0 && page.first < 40 && 35 < page.first + page.elements {
            assert!(
                sealed
                    .clone()
                    .all(|byte| fetched.iter().any(|read| read.contains(&byte))),
                "selected page payload and checksum were not fully read at {sealed:?}"
            );
        } else {
            assert!(fetched.is_empty(), "unselected page was read at {sealed:?}");
        }
    }
}

#[test]
fn checksum_error_after_a_valid_page_does_not_publish_or_advance_a_batch() {
    let bad = observed_pages(CHECKSUMMED_PAGES)
        .find(|page| page.column == 0 && page.first == 32)
        .unwrap();
    for corrupt in [bad.offset, bad.offset + bad.stored] {
        let mut bytes = CHECKSUMMED.to_vec();
        bytes[corrupt as usize] ^= 1;
        let file = open(MemorySource::new(bytes));
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let ntuple = file.open_rntuple(&key).unwrap();
        let field = ntuple.schema().field_named(b"event").unwrap().unwrap();
        let mut reader = ntuple
            .prepare(&field)
            .unwrap()
            .reader(10..40, 40, 160)
            .unwrap();
        let retained = file.accounting().retained_bytes;
        let error = reader.try_next_batch().err().unwrap();
        assert_eq!(error.kind, ErrorKind::Malformed);
        assert_eq!(error.context, "RNTuple sealed page checksum mismatch");
        assert_eq!(error.offset, bad.offset);
        assert_eq!(error.requested_bytes, bad.stored + 8);
        let context = error.read_context.unwrap();
        assert_eq!(context.entries, Some(10..40));
        assert_eq!(context.dataset_key_offset, key.offset());
        assert_eq!(context.field_index, Some(0));
        assert_eq!(context.accounting.retained_bytes, retained);
        assert_eq!(reader.next_entry(), 10);
        assert!(reader.try_next_batch().unwrap().is_none());

        let other = ntuple.schema().field_named(b"other").unwrap().unwrap();
        let mut reader = ntuple
            .prepare(&other)
            .unwrap()
            .reader(10..40, 40, 160)
            .unwrap();
        let batch = reader.try_next_batch().unwrap().unwrap();
        assert!(
            batch
                .column(&other)
                .unwrap()
                .as_i32()
                .unwrap()
                .iter()
                .copied()
                .eq(15..45)
        );
    }
}

#[test]
fn reads_a_large_cluster_under_a_limit_smaller_than_its_column_and_retries_pressure() {
    let file = open(MemorySource::new(CHECKSUMMED));
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"event").unwrap().unwrap();
    let mut reader = ntuple
        .prepare(&field)
        .unwrap()
        .parallel_reader(117..260, 64, 224, ParallelOptions::new(3, 8192).unwrap())
        .unwrap();
    let budget = file.memory_budget();
    let cluster_bytes: u64 = observed_pages(CHECKSUMMED_PAGES)
        .filter(|page| page.cluster == 2 && page.column == 0)
        .map(|page| page.stored)
        .sum();
    let limit = cluster_bytes - 1;
    budget.set_limit(limit).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(first.entry_range(), 117..173);
    let remaining = limit - file.accounting().retained_bytes;
    let pressure = budget.reserve(remaining - 300).unwrap();
    let retained = file.accounting().retained_bytes;
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(reader.next_entry(), 173);
    assert_eq!(file.accounting().retained_bytes, retained);
    drop(pressure);
    let tail = reader.batches().collect::<Result<Vec<_>, _>>().unwrap();
    let got = std::iter::once(&first)
        .chain(tail.iter())
        .flat_map(|batch| batch.column(&field).unwrap().as_i32().unwrap())
        .copied();
    assert!(got.eq((117..260).map(expected)));
    assert!(file.accounting().peak_bytes <= limit);
}

fn redirect_page(
    bytes: &mut [u8],
    extent: RNTupleEnvelopeExtent,
    page: &ObservedPage,
    new_offset: u64,
) {
    let elements = if page.checksum_bytes == 0 {
        page.elements as i32
    } else {
        -(page.elements as i32)
    };
    let mut entry = Vec::new();
    entry.extend_from_slice(&elements.to_le_bytes());
    entry.extend_from_slice(&(page.stored as u32).to_le_bytes());
    entry.extend_from_slice(&page.offset.to_le_bytes());
    let start = extent.offset as usize;
    let end = start + extent.stored_bytes as usize;
    let (data, checksum) = bytes[start..end].split_at_mut(extent.stored_bytes as usize - 8);
    assert_eq!(extent.stored_bytes, extent.decoded_bytes);
    let matches = data
        .windows(entry.len())
        .enumerate()
        .filter_map(|(index, value)| (value == entry).then_some(index))
        .collect::<Vec<_>>();
    let [position] = matches[..] else {
        panic!("expected one selected page location in fixture")
    };
    data[position + 8..position + 16].copy_from_slice(&new_offset.to_le_bytes());
    checksum.copy_from_slice(&xxh3_64(data).to_le_bytes());
}

#[test]
fn checks_the_selected_page_locator_even_with_a_valid_page_list_checksum() {
    let good = open(MemorySource::new(CHECKSUMMED));
    let keys = good.key_catalog();
    let ntuple = good
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let extent = ntuple.cluster_groups()[0].page_list;
    let page = observed_pages(CHECKSUMMED_PAGES).next().unwrap();
    let mut bytes = CHECKSUMMED.to_vec();
    redirect_page(&mut bytes, extent, &page, u64::MAX);
    let file = open(MemorySource::new(bytes));
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"event").unwrap().unwrap();
    let mut reader = ntuple.prepare(&field).unwrap().reader(0..1, 1, 4).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(
        (error.kind, error.context),
        (ErrorKind::Malformed, "invalid RNTuple sealed page extent")
    );
    assert_eq!(reader.next_entry(), 0);
}

#[test]
fn rejects_partial_page_overlap_across_clusters_and_batch_boundaries() {
    let original = open(MemorySource::new(UNCHECKED));
    let keys = original.key_catalog();
    let ntuple = original
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let earlier = observed_pages(UNCHECKED_PAGES)
        .find(|page| page.column == 0 && page.first == 69)
        .unwrap();
    let later = observed_pages(UNCHECKED_PAGES)
        .find(|page| page.column == 0 && page.first == 90)
        .unwrap();
    let mut bytes = UNCHECKED.to_vec();
    redirect_page(
        &mut bytes,
        ntuple.cluster_groups()[1].page_list,
        &later,
        earlier.offset + 4,
    );
    let file = open(MemorySource::new(bytes));
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"event").unwrap().unwrap();
    let prepared = ntuple.prepare(&field).unwrap();
    for cap in [1, 2] {
        let mut reader = prepared.reader(89..91, cap, 8).unwrap();
        if cap == 1 {
            assert_eq!(
                reader.try_next_batch().unwrap().unwrap().entry_range(),
                89..90
            );
        }
        let error = reader
            .try_next_batch()
            .err()
            .expect("partial overlap must fail");
        assert_eq!(
            (error.kind, error.context),
            (
                ErrorKind::Malformed,
                "partially overlapping RNTuple page locators"
            )
        );
        assert_eq!(reader.next_entry(), if cap == 1 { 90 } else { 89 });
    }
}

#[test]
fn permits_identical_page_locations_across_clusters() {
    let original = open(MemorySource::new(UNCHECKED));
    let keys = original.key_catalog();
    let ntuple = original
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let first = observed_pages(UNCHECKED_PAGES).next().unwrap();
    let shared = observed_pages(UNCHECKED_PAGES)
        .find(|page| page.column == 0 && page.first == 37)
        .unwrap();
    assert_eq!(first.stored, shared.stored);
    let mut bytes = UNCHECKED.to_vec();
    redirect_page(
        &mut bytes,
        ntuple.cluster_groups()[0].page_list,
        &shared,
        first.offset,
    );
    let file = open(MemorySource::new(bytes));
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"event").unwrap().unwrap();
    let batch = ntuple
        .prepare(&field)
        .unwrap()
        .reader(31..38, 7, 28)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let values = batch.column(&field).unwrap().as_i32().unwrap();
    assert!(values[..6].iter().copied().eq((31..37).map(expected)));
    assert_eq!(values[6], expected(0));
}

#[test]
fn covered_extension_bytes_are_verified_before_reading_pages() {
    let good = open(MemorySource::new(CHECKSUMMED));
    let keys = good.key_catalog();
    let ntuple = good
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let extent = ntuple.footer();
    assert_eq!(extent.stored_bytes, extent.decoded_bytes);
    let start = extent.offset as usize;
    let end = start + extent.stored_bytes as usize;
    let mut bytes = CHECKSUMMED.to_vec();
    let (data, checksum) = bytes[start..end].split_at_mut(extent.stored_bytes as usize - 8);
    // Replace the four empty schema extension lists with the valid empty record.
    // This makes room for an unknown trailing extension without moving the envelope.
    let extension = 24;
    assert_eq!(
        u64::from_le_bytes(data[extension..extension + 8].try_into().unwrap()),
        56
    );
    let tail = data.len() - 48;
    data.copy_within(extension + 56.., extension + 8);
    data[extension..extension + 8].copy_from_slice(&8u64.to_le_bytes());
    data[tail..].fill(0xa7);
    checksum.copy_from_slice(&xxh3_64(data).to_le_bytes());

    let file = open(MemorySource::new(&bytes));
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"event").unwrap().unwrap();
    let batch = ntuple
        .prepare(&field)
        .unwrap()
        .reader(0..1, 1, 4)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), [i32::MIN]);

    bytes[start + tail + 1] ^= 1;
    let file = open(MemorySource::new(bytes));
    let keys = file.key_catalog();
    let error = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .err()
        .unwrap();
    assert_eq!(
        (error.kind, error.context),
        (ErrorKind::Malformed, "RNTuple envelope checksum mismatch")
    );
    assert_eq!(error.offset, extent.offset);
}

#[test]
fn native_reads_require_a_field_from_the_opened_schema_and_checked_targets() {
    let file = open(MemorySource::new(UNCHECKED));
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let ntuple = file.open_rntuple(&key).unwrap();
    let second = file.open_rntuple(&key).unwrap();
    let foreign = second.schema().field_named(b"event").unwrap().unwrap();
    assert_eq!(
        ntuple.prepare(&foreign).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    let field = ntuple.schema().field_named(b"event").unwrap().unwrap();
    let prepared = ntuple.prepare(&field).unwrap();
    for (range, cap, bytes) in [(0..ntuple.entries() + 1, 1, 4), (0..1, 0, 4), (0..1, 1, 3)] {
        assert_eq!(
            prepared.reader(range, cap, bytes).err().unwrap().kind,
            ErrorKind::InvalidRequest
        );
    }
    assert!(
        prepared
            .reader(0..0, 1, 4)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .is_none()
    );
}
