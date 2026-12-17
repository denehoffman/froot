use super::{Choice, READ_BUDGET, check_choice, dataset, open, seeded::Random};
use froot::{Error, ErrorKind, RNTupleEnvelopeExtent};
use std::{fmt::Write, ops::Range, path::Path};
use xxhash_rust::xxh3::xxh3_64;

#[derive(Clone, Copy)]
struct Fixture {
    name: &'static str,
    bytes: &'static [u8],
}

macro_rules! fixture {
    ($name:literal) => {
        Fixture {
            name: $name,
            bytes: include_bytes!(concat!("../", $name)),
        }
    };
}

const NATIVE: Fixture = fixture!("rntuple_i32/checksummed.root");
const CHOICES: Fixture = fixture!("rntuple_choices/producer.root");
const DEFERRED: Fixture = fixture!("rntuple_deferred/producer.root");
const ALIASES: Fixture = fixture!("rntuple_aliases/producer.root");
const ATTRIBUTES: Fixture = fixture!("rntuple_attributes/producer.root");
const STREAMED: Fixture = fixture!("rntuple_streamed/producer.root");

enum Read {
    Open,
    Field {
        name: &'static [u8],
        entries: Range<u64>,
        retained_i32: Option<i32>,
    },
    Linked,
}

struct Case {
    name: &'static str,
    fixture: Fixture,
    offset: usize,
    before: u8,
    replacement: u8,
    sealed: Option<Range<usize>>,
    read: Read,
    kind: ErrorKind,
    context: &'static str,
    observed_version: Option<u16>,
}

#[test]
fn seeded_partitions_preserve_deferred_and_alternate_representations() {
    let deferred = open(DEFERRED.bytes);
    let deferred = dataset(&deferred, b"events");
    let aliases = open(ALIASES.bytes);
    let aliases = dataset(&aliases, b"events");
    let choice = deferred.schema().field_named(b"choice").unwrap().unwrap();
    let choice_plan = deferred.prepare(&choice).unwrap();
    let alias = aliases.schema().field_named(b"alias").unwrap().unwrap();
    let alias_plan = aliases.prepare(&alias).unwrap();
    for seed in [1, 23, 0xc0de] {
        let mut random = Random(seed);
        let first = random.next() % 3;
        let cap = 1 + (random.next() % 6) as usize;
        let mut choices = choice_plan.reader(first..14, cap, 1024).unwrap();
        for batch in choices.batches() {
            let batch = batch.unwrap();
            for (row, entry) in batch.entry_range().enumerate() {
                let expected = match entry {
                    0..4 => Choice::Valueless,
                    entry if entry.is_multiple_of(2) => Choice::Int(10 * entry as i32),
                    entry => Choice::Real((entry as f64 + 0.25).to_bits()),
                };
                check_choice(batch.row(row).unwrap().choice(&choice).unwrap(), expected);
            }
        }
        assert_eq!(choices.next_entry(), 14);
        let mut aliased = alias_plan.reader(first..17, cap, 1024).unwrap();
        for batch in aliased.batches() {
            let batch = batch.unwrap();
            let values = batch.column(&alias).unwrap().as_i32().unwrap();
            assert!(
                values
                    .iter()
                    .copied()
                    .eq(batch.entry_range().map(|entry| 77 * entry as i32 - 600))
            );
        }
        assert_eq!(aliased.next_entry(), 17);
    }
}

#[test]
fn single_byte_mutations_report_context_without_publishing_a_failed_batch() {
    let mut trace = String::from(
        "seed\tcase\tfixture\toffset\tbefore\tafter\tsealed_body\tkind\tcontext\terror_offset\n",
    );
    for seed in [1, 23, 0xc0de] {
        let mut random = Random(seed);
        for case in cases(&mut random) {
            eprintln!(
                "seed={seed:#018x} case={} offset={}",
                case.name, case.offset
            );
            let mut input = case.fixture.bytes.to_vec();
            assert_eq!(input[case.offset], case.before);
            assert_ne!(case.before, case.replacement);
            input[case.offset] = case.replacement;
            let sealed = case.sealed.as_ref().map_or_else(
                || "-".to_owned(),
                |body| {
                    assert!(body.contains(&case.offset));
                    let checksum = xxh3_64(&input[body.clone()]);
                    input[body.end..body.end + 8].copy_from_slice(&checksum.to_le_bytes());
                    format!("{}..{}", body.start, body.end)
                },
            );
            let error = replay(&case, &input);
            assert_eq!((error.kind, error.context), (case.kind, case.context));
            assert_eq!(
                error
                    .object_context()
                    .and_then(|class| class.observed_version),
                case.observed_version
            );
            assert!(error.offset < input.len() as u64);
            writeln!(
                trace,
                "{seed:016x}\t{}\t{}\t{}\t{:02x}\t{:02x}\t{sealed}\t{:?}\t{}\t{}",
                case.name,
                case.fixture.name,
                case.offset,
                case.before,
                case.replacement,
                error.kind,
                error.context,
                error.offset
            )
            .unwrap();
        }
    }
    if let Some(directory) = std::env::var_os("FROOT_RNTUPLE_GENERATED_OUTPUT") {
        std::fs::write(Path::new(&directory).join("mutations.tsv"), &trace).unwrap();
    } else {
        assert_eq!(trace, include_str!("mutations.tsv"));
    }
}

fn replay(case: &Case, bytes: &[u8]) -> Error {
    let file = open(bytes);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let error = match &case.read {
        Read::Open => {
            let retained = file.accounting().retained_bytes;
            let error = file.open_rntuple(&key).err().expect("malformed envelope");
            assert_eq!(file.accounting().retained_bytes, retained);
            error
        }
        Read::Field {
            name,
            entries,
            retained_i32,
        } => {
            let ntuple = file.open_rntuple(&key).unwrap();
            let field = ntuple.schema().field_named(name).unwrap().unwrap();
            let plan = ntuple.prepare(&field).unwrap();
            let preceding = u64::from(retained_i32.is_some());
            let cap = (entries.end - entries.start) as usize;
            let mut reader = plan
                .reader(entries.start - preceding..entries.end, cap, 8192)
                .unwrap();
            let previous = retained_i32.map(|_| reader.try_next_batch().unwrap().unwrap());
            let retained = file.accounting().retained_bytes;
            let error = reader.try_next_batch().err().expect("malformed field");
            let context = error.read_context.as_ref().unwrap();
            assert_eq!(context.dataset_key_offset, key.offset());
            assert!(context.field_index.is_some());
            assert_eq!(context.entries.as_ref(), Some(entries));
            assert_eq!(reader.next_entry(), entries.start);
            assert_eq!(file.accounting().retained_bytes, retained);
            assert!(reader.try_next_batch().unwrap().is_none());
            if let (Some(batch), Some(expected)) = (previous, retained_i32) {
                assert_eq!(batch.entry_range(), entries.start - 1..entries.start);
                assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), [*expected]);
                // The locator edit affects only the event lane.
                let sibling = ntuple.schema().field_named(b"other").unwrap().unwrap();
                let other = ntuple
                    .prepare(&sibling)
                    .unwrap()
                    .reader(entries.clone(), cap, 8192)
                    .unwrap()
                    .try_next_batch()
                    .unwrap()
                    .unwrap();
                assert_eq!(other.entry_range(), *entries);
                assert!(
                    other
                        .column(&sibling)
                        .unwrap()
                        .as_i32()
                        .unwrap()
                        .iter()
                        .copied()
                        .eq(entries.clone().map(|entry| entry as i32 + 5))
                );
            }
            error
        }
        Read::Linked => {
            let ntuple = file.open_rntuple(&key).unwrap();
            let set = ntuple.open_attribute_set("calibration").unwrap().unwrap();
            let mut reader = set.reader(0..2, 2, 4096).unwrap();
            let retained = file.accounting().retained_bytes;
            let error = reader
                .try_next_batch()
                .err()
                .expect("malformed linked range");
            assert_eq!(error.read_context.as_ref().unwrap().entries, Some(0..2));
            assert_eq!(reader.next_entry(), 0);
            assert_eq!(file.accounting().retained_bytes, retained);
            assert!(reader.try_next_batch().unwrap().is_none());
            error
        }
    };
    assert!(file.accounting().peak_bytes <= READ_BUDGET);
    error
}

fn raw(extent: RNTupleEnvelopeExtent) -> Range<usize> {
    assert_eq!(extent.stored_bytes, extent.decoded_bytes);
    extent.offset as usize..(extent.offset + extent.stored_bytes) as usize - 8
}

fn frame_end(bytes: &[u8], at: usize) -> usize {
    at + i64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()).unsigned_abs() as usize
}

fn offset_at(bytes: &[u8], at: usize) -> usize {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()) as usize
}

fn size_at(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

fn column(bytes: &[u8], list: &Range<usize>, lane: usize) -> usize {
    // The selected page lists start with a cluster summary followed by the
    // location list and the first cluster's column list.
    let first = frame_end(bytes, list.start + 16) + 24;
    (0..lane).fold(first, |at, _| frame_end(bytes, at))
}

fn page(bytes: &[u8], locator: usize) -> Range<usize> {
    assert!(i32::from_le_bytes(bytes[locator..locator + 4].try_into().unwrap()) < 0);
    let start = offset_at(bytes, locator + 8);
    start..start + size_at(bytes, locator + 4)
}

fn group(fixture: Fixture, index: usize) -> Range<usize> {
    let file = open(fixture.bytes);
    raw(dataset(&file, b"events").cluster_groups()[index].page_list)
}

fn linked_lengths() -> Range<usize> {
    let bytes = ATTRIBUTES.bytes;
    let file = open(bytes);
    let footer = raw(dataset(&file, b"events").footer());
    let groups = frame_end(bytes, footer.start + 24);
    let first_link = frame_end(bytes, groups) + 12;
    let second_link = frame_end(bytes, first_link);
    let anchor = offset_at(bytes, second_link + 20);
    let linked_footer =
        u64::from_be_bytes(bytes[anchor + 38..anchor + 46].try_into().unwrap()) as usize;
    let group = frame_end(bytes, linked_footer + 24) + 12;
    let start = offset_at(bytes, group + 40);
    let list = start..start + size_at(bytes, group + 36) - 8;
    page(bytes, column(bytes, &list, 1) + 12)
}

fn cases(random: &mut Random) -> [Case; 8] {
    let native = open(NATIVE.bytes);
    let header = raw(dataset(&native, b"events").header());
    let checksum_byte = header.end;
    let locators = group(NATIVE, 1);
    let locator_size = column(NATIVE.bytes, &locators, 0) + 16;
    let choices = group(CHOICES, 0);
    let optional = page(CHOICES.bytes, column(CHOICES.bytes, &choices, 0) + 12);
    let switch = page(CHOICES.bytes, column(CHOICES.bytes, &choices, 2) + 12);
    let deferred = open(DEFERRED.bytes);
    let footer = raw(dataset(&deferred, b"events").footer());
    let first_column = frame_end(DEFERRED.bytes, footer.start + 32) + 12;
    let representations = group(ALIASES, 1);
    let empty_char = column(ALIASES.bytes, &representations, 10);
    assert_eq!(frame_end(ALIASES.bytes, empty_char) - empty_char, 24);
    assert_eq!(size_at(ALIASES.bytes, empty_char + 8), 0);
    let attribute = linked_lengths();
    let streamer_list = group(STREAMED, 0);
    let streamer = page(
        STREAMED.bytes,
        column(STREAMED.bytes, &streamer_list, 2) + 12 + 2 * 16,
    );
    let new_version = 5 + (random.next() % 3) as u8;
    let field = |name, entries| Read::Field {
        name,
        entries,
        retained_i32: None,
    };
    [
        Case {
            name: "header-checksum",
            fixture: NATIVE,
            offset: checksum_byte,
            before: NATIVE.bytes[checksum_byte],
            replacement: NATIVE.bytes[checksum_byte] ^ (1 << (random.next() % 8)),
            sealed: None,
            read: Read::Open,
            kind: ErrorKind::Malformed,
            context: "RNTuple envelope checksum mismatch",
            observed_version: None,
        },
        Case {
            name: "locator-size",
            fixture: NATIVE,
            offset: locator_size,
            before: 128,
            replacement: 129 + (random.next() % 7) as u8,
            sealed: Some(locators),
            read: Read::Field {
                name: b"event",
                entries: 90..91,
                retained_i32: Some(-21),
            },
            kind: ErrorKind::Malformed,
            context: "invalid RNTuple sealed page extent",
            observed_version: None,
        },
        Case {
            name: "optional-coordinate",
            fixture: CHOICES,
            offset: optional.start,
            before: 0,
            replacement: 2,
            sealed: Some(optional),
            read: field(b"maybe", 0..1),
            kind: ErrorKind::Malformed,
            context: "RNTuple optional contains more than one element",
            observed_version: None,
        },
        Case {
            name: "variant-tag",
            fixture: CHOICES,
            offset: switch.start + 8,
            before: 1,
            replacement: 3 + (random.next() % 4) as u8,
            sealed: Some(switch),
            read: field(b"choice", 0..2),
            kind: ErrorKind::Malformed,
            context: "RNTuple variant tag exceeds declared alternatives",
            observed_version: None,
        },
        Case {
            name: "deferred-boundary",
            fixture: DEFERRED,
            offset: first_column + 20,
            before: 4,
            replacement: 5,
            sealed: Some(footer),
            read: field(b"scalar", 3..6),
            kind: ErrorKind::Malformed,
            context: "RNTuple page elements exceed its cluster",
            observed_version: None,
        },
        Case {
            name: "representation-suppression",
            fixture: ALIASES,
            offset: empty_char + 19,
            before: 0,
            replacement: 0x80,
            sealed: Some(representations),
            read: field(b"copy", 5..8),
            kind: ErrorKind::Malformed,
            context: "RNTuple suppressed column carries unexpected data",
            observed_version: None,
        },
        Case {
            name: "linked-range",
            fixture: ATTRIBUTES,
            offset: attribute.start + 8,
            before: 3,
            replacement: 10 + (random.next() % 4) as u8,
            sealed: Some(attribute),
            read: Read::Linked,
            kind: ErrorKind::Malformed,
            context: "RNTuple attribute range exceeds its owner entries",
            observed_version: None,
        },
        Case {
            name: "streamed-version",
            fixture: STREAMED,
            offset: streamer.start + 21,
            before: 4,
            replacement: new_version,
            sealed: Some(streamer),
            read: field(b"p4", 0..3),
            kind: ErrorKind::Unsupported,
            context: "nested source version differs from prepared decoder",
            observed_version: Some(u16::from(new_version)),
        },
    ]
}
