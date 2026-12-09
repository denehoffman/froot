use froot::{
    ErrorKind, FieldValues, ParallelOptions, PrimitiveSlice, PrimitiveType, RNTupleFieldTarget,
    RNTupleInput, RNTupleWriteField, RNTupleWriteOptions, RNTupleWriter, ReadOptions, RootFile,
    Shape,
    io::{ByteSource, MemorySource},
};
use std::{
    io::{self, Cursor},
    sync::atomic::{AtomicBool, Ordering},
};
use xxhash_rust::xxh3::xxh3_64;

const PRODUCER: &[u8] = include_bytes!("fixtures/rntuple_strings/producer.root");
const INDEX32: &[u8] = include_bytes!("fixtures/rntuple_strings/index32.root");
const ENTRIES: usize = 15;

fn value(entry: usize) -> Vec<u8> {
    if (5..10).contains(&entry) {
        return Vec::new();
    }
    match entry % 5 {
        0 => Vec::new(),
        1 => b"plain".to_vec(),
        2 => b"x\0y".to_vec(),
        3 => vec![0xff, 0, 0x80, b'z'],
        _ => (0..101).map(|i| (i * 73 + entry) as u8).collect(),
    }
}

#[test]
fn writes_strings_alongside_native_fields_with_explicit_lengths() {
    let options = RNTupleWriteOptions::new(64_000, 2, 5).unwrap();
    let targets = [
        RNTupleWriteField::Bytes(b"value"),
        RNTupleWriteField::Native(RNTupleFieldTarget {
            name: b"entry",
            primitive: PrimitiveType::I32,
            dimensions: &[],
        }),
    ];
    let mut writer =
        RNTupleWriter::new_fields(Cursor::new(Vec::new()), b"events", &targets, options).unwrap();
    let values: Vec<_> = (0..ENTRIES).map(value).collect();
    let strings: Vec<_> = values.iter().map(Vec::as_slice).collect();
    let numbers: Vec<_> = (0..ENTRIES as i32).collect();
    for span in [0..1, 1..8, 8..15] {
        writer
            .append_columns(&[
                RNTupleInput::Bytes(&strings[span.clone()]),
                RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::I32(&numbers[span]))),
            ])
            .unwrap();
    }
    let planned: Vec<_> = writer.physical_columns().collect();
    let output = writer.finish().unwrap().destination.into_inner();
    let file = open(&output);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(ntuple.physical_columns(), planned);
    let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
    let mut reader = ntuple
        .prepare(&field)
        .unwrap()
        .reader(0..ENTRIES as u64, 7, 140)
        .unwrap();
    for batch in reader.batches() {
        let batch = batch.unwrap();
        let got = batch.column(&field).unwrap().as_bytes().unwrap();
        for (local, entry) in batch.entry_range().enumerate() {
            assert_eq!(got.row(local).unwrap(), strings[entry as usize]);
        }
    }
    if let Some(path) = std::env::var_os("FROOT_RNTUPLE_STRING_OUTPUT") {
        std::fs::write(path, output).unwrap();
    }
}

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(64_000).unwrap(),
    )
    .unwrap()
}

#[test]
fn reads_native_string_bytes_across_pages_and_empty_clusters() {
    check_string_input(PRODUCER, 64);
    check_string_input(INDEX32, 32);
}

fn check_string_input(source: &[u8], bits: u16) {
    let file = open(source);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
    assert_eq!(field.shape(), Some(Shape::Bytes));
    let plan = ntuple.prepare(&field).unwrap();
    assert_eq!(
        plan.physical_columns()
            .map(|column| column.bits_on_storage)
            .collect::<Vec<_>>(),
        [bits, 8]
    );
    let mut reader = plan.reader(1..ENTRIES as u64, 7, 140).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    let others: Vec<_> = reader.batches().collect::<Result<_, _>>().unwrap();
    assert_eq!(reader.next_entry(), ENTRIES as u64);
    drop(reader);
    drop(ntuple);
    drop(file);
    let mut entry = 1;
    for batch in std::iter::once(&first).chain(others.iter()) {
        let bytes = batch.column(&field).unwrap().as_bytes().unwrap();
        assert_eq!(bytes.offsets()[0], 0);
        for row in 0..batch.len() {
            let expected = value(entry);
            let global = batch.entry_at(row).unwrap();
            assert_eq!(global, entry as u64);
            assert_eq!(bytes.row(row).unwrap(), expected);
            assert_eq!(batch.row(row).unwrap().bytes(&field).unwrap(), expected);
            if entry == 2 {
                assert_eq!(bytes.utf8(row).unwrap(), "x\0y");
            }
            if entry == 3 {
                assert_eq!(bytes.utf8(row).unwrap_err().kind, ErrorKind::InvalidRequest);
            }
            entry += 1;
        }
    }
    assert_eq!(entry, ENTRIES);
}

#[test]
fn rejects_nonmonotonic_offsets_even_with_a_valid_page_checksum() {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let extent = ntuple.cluster_groups()[0].page_list;
    assert_eq!(extent.stored_bytes, extent.decoded_bytes);
    let start = extent.offset as usize;
    let envelope = &PRODUCER[start..start + extent.stored_bytes as usize];
    let summaries =
        i64::from_le_bytes(envelope[16..24].try_into().unwrap()).unsigned_abs() as usize;
    let page = 16 + summaries + 3 * 12;
    assert_eq!(
        i32::from_le_bytes(envelope[page..page + 4].try_into().unwrap()),
        -2
    );
    let size = u32::from_le_bytes(envelope[page + 4..page + 8].try_into().unwrap()) as usize;
    let offset = u64::from_le_bytes(envelope[page + 8..page + 16].try_into().unwrap()) as usize;
    let mut bad = PRODUCER.to_vec();
    assert_eq!(bad[offset..offset + 8], 0u64.to_le_bytes());
    assert_eq!(bad[offset + 8..offset + 16], 5u64.to_le_bytes());
    bad[offset..offset + 8].copy_from_slice(&6u64.to_le_bytes());
    let checksum = xxh3_64(&bad[offset..offset + size]);
    bad[offset + size..offset + size + 8].copy_from_slice(&checksum.to_le_bytes());

    let file = open(&bad);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
    let mut reader = ntuple.prepare(&field).unwrap().reader(1..3, 3, 64).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(
        (error.kind, error.context),
        (
            ErrorKind::Malformed,
            "RNTuple string offsets are decreasing or outside the byte column"
        )
    );
    assert_eq!(reader.next_entry(), 1);
    let independent = ntuple.schema().field_named(b"entry").unwrap().unwrap();
    let batch = ntuple
        .prepare(&independent)
        .unwrap()
        .reader(1..3, 3, 64)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(
        batch.column(&independent).unwrap().as_i32().unwrap(),
        [1, 2]
    );
}

#[test]
fn parallel_byte_reads_reject_conflicting_lookahead_before_fetching_it() {
    // ROOT's page inventory puts cluster 0's final byte page at 812 (one data
    // byte plus checksum) and cluster 2's second byte page at 1813.
    const CONFLICT: u64 = 813;
    const REDIRECTED: u64 = 1813;
    struct Trace {
        source: MemorySource<Vec<u8>>,
        read_conflict: AtomicBool,
    }
    impl ByteSource for Trace {
        fn len(&self) -> u64 {
            self.source.len()
        }

        fn read_exact_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
            if offset == CONFLICT {
                self.read_conflict.store(true, Ordering::Relaxed);
            }
            self.source.read_exact_at(offset, buffer)
        }
    }
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let mut bytes = PRODUCER.to_vec();
    let mut rewritten = 0;
    for group in ntuple.cluster_groups() {
        let extent = group.page_list;
        assert_eq!(extent.stored_bytes, extent.decoded_bytes);
        let start = extent.offset as usize;
        let end = start + extent.stored_bytes as usize;
        let (body, checksum) = bytes[start..end].split_at_mut(extent.stored_bytes as usize - 8);
        if let Some(at) = body
            .windows(8)
            .position(|bytes| bytes == REDIRECTED.to_le_bytes())
        {
            body[at..at + 8].copy_from_slice(&CONFLICT.to_le_bytes());
            checksum.copy_from_slice(&xxh3_64(body).to_le_bytes());
            rewritten += 1;
        }
    }
    assert_eq!(rewritten, 1);

    let source = Trace {
        source: MemorySource::new(bytes),
        read_conflict: AtomicBool::default(),
    };
    let file = RootFile::from_source(source, ReadOptions::with_budget(64_000).unwrap()).unwrap();
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
    let options = ParallelOptions::new(4, 8192).unwrap();
    let mut reader = ntuple
        .prepare(&field)
        .unwrap()
        .parallel_reader(4..15, 6, 1024, options)
        .unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(first.entry_range(), 4..10);
    file.source().read_conflict.store(false, Ordering::Relaxed);
    let error = reader.try_next_batch().err().unwrap();
    assert!(!file.source().read_conflict.load(Ordering::Relaxed));
    assert_eq!(error.kind, ErrorKind::Malformed);
    assert_eq!(error.context, "partially overlapping RNTuple page locators");
    assert_eq!(reader.next_entry(), 10);
}

#[test]
fn retries_byte_batch_pressure_at_the_same_entry() {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
    let plan = ntuple.prepare(&field).unwrap();
    let mut reader = plan.reader(3..5, 1, 32).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    let budget = file.memory_budget();
    let baseline = budget.snapshot();
    budget.set_limit(baseline.retained_bytes).unwrap();
    assert_eq!(
        reader.try_next_batch().err().unwrap().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(reader.next_entry(), 4);
    assert_eq!(budget.snapshot().retained_bytes, baseline.retained_bytes);
    drop(first);
    budget.set_limit(baseline.limit_bytes).unwrap();
    let second = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(second.entry_range(), 4..5);
    assert_eq!(
        second
            .column(&field)
            .unwrap()
            .as_bytes()
            .unwrap()
            .row(0)
            .unwrap(),
        value(4)
    );
}

#[test]
fn reserves_string_page_locations_before_writes_and_finishes_with_that_budget() {
    let options = RNTupleWriteOptions::new(64_000, 2, 5).unwrap();
    let mut writer = RNTupleWriter::new_fields(
        Cursor::new(Vec::new()),
        b"events",
        &[RNTupleWriteField::Bytes(b"value")],
        options,
    )
    .unwrap();
    let data = value(4);
    let rows = [data.as_slice()];
    let input = [RNTupleInput::Bytes(&rows)];
    let budget = writer.memory_budget();
    let baseline = budget.snapshot();
    budget.set_limit(baseline.retained_bytes).unwrap();
    assert_eq!(
        writer.append_columns(&input).unwrap_err().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(writer.entries(), 0);
    assert_eq!(budget.snapshot().retained_bytes, baseline.retained_bytes);
    budget.set_limit(baseline.limit_bytes).unwrap();
    writer.append_columns(&input).unwrap();
    budget.set_limit(budget.snapshot().retained_bytes).unwrap();
    assert_eq!(writer.finish().unwrap().entries, 1);
}
