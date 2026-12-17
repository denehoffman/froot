use froot::{
    ErrorKind, ReadOptions, RootFile,
    io::{ByteSource, MemorySource},
};
use std::{cell::RefCell, io, ops::Range};
use xxhash_rust::xxh3::xxh3_64;

const BUDGET: u64 = 16 * 1024 * 1024;
const ENTRIES: u64 = 769;

struct Profile {
    bytes: &'static [u8],
    layout: &'static str,
    enabled: bool,
    disabled: &'static str,
}

const RAW: Profile = Profile {
    bytes: include_bytes!("fixtures/rntuple_codecs/raw.root"),
    layout: include_str!("fixtures/rntuple_codecs/raw.layout"),
    enabled: true,
    disabled: "",
};
const ZLIB: Profile = Profile {
    bytes: include_bytes!("fixtures/rntuple_codecs/zlib.root"),
    layout: include_str!("fixtures/rntuple_codecs/zlib.layout"),
    enabled: cfg!(feature = "zlib"),
    disabled: "ROOT zlib feature is disabled",
};
const LZ4: Profile = Profile {
    bytes: include_bytes!("fixtures/rntuple_codecs/lz4.root"),
    layout: include_str!("fixtures/rntuple_codecs/lz4.layout"),
    enabled: cfg!(feature = "lz4"),
    disabled: "ROOT LZ4 feature is disabled",
};
const ZSTD: Profile = Profile {
    bytes: include_bytes!("fixtures/rntuple_codecs/zstd.root"),
    layout: include_str!("fixtures/rntuple_codecs/zstd.layout"),
    enabled: cfg!(feature = "zstd"),
    disabled: "ROOT Zstandard feature is disabled",
};
const XZ: Profile = Profile {
    bytes: include_bytes!("fixtures/rntuple_codecs/xz.root"),
    layout: include_str!("fixtures/rntuple_codecs/xz.layout"),
    enabled: cfg!(feature = "lzma"),
    disabled: "ROOT XZ feature is disabled",
};

impl Profile {
    fn location(&self, prefix: &str) -> (usize, usize) {
        let row = self
            .layout
            .lines()
            .find_map(|row| row.strip_prefix(prefix))
            .unwrap();
        let mut numbers = row
            .split_ascii_whitespace()
            .map(|value| value.parse::<usize>().unwrap());
        (numbers.next().unwrap(), numbers.next().unwrap())
    }
}

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(BUDGET).unwrap(),
    )
    .unwrap()
}

fn value(entry: u64) -> i32 {
    51 - (entry / 16) as i32
}

struct TracedSource<'a> {
    input: MemorySource<&'a [u8]>,
    fetched: RefCell<Vec<Range<u64>>>,
}

impl ByteSource for TracedSource<'_> {
    fn len(&self) -> u64 {
        self.input.len()
    }

    fn read_exact_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
        self.fetched
            .borrow_mut()
            .push(offset..offset + buffer.len() as u64);
        self.input.read_exact_at(offset, buffer)
    }
}

#[test]
fn reads_root_produced_pages_and_envelopes_or_reports_the_disabled_codec() {
    for profile in [RAW, ZLIB, LZ4, ZSTD, XZ] {
        let file = open(profile.bytes);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let result = file.open_rntuple(&key);
        if !profile.enabled {
            let error = result.err().unwrap();
            assert_eq!(error.kind, ErrorKind::Unsupported);
            assert_eq!(error.context, profile.disabled);
            assert_eq!(error.offset, profile.location("header ").0 as u64);
            continue;
        }
        let ntuple = result.unwrap();
        assert_eq!(ntuple.entries(), ENTRIES);
        for (name, expected) in [
            (b"value", value as fn(u64) -> i32),
            (b"other", |entry| (entry % 13) as i32),
        ] {
            let field = ntuple.schema().field_named(name).unwrap().unwrap();
            let prepared = ntuple.prepare(&field).unwrap();
            let mut reader = prepared.reader(53..ENTRIES, 97, 388).unwrap();
            for result in reader.batches() {
                let batch = result.unwrap();
                let values = batch.column(&field).unwrap();
                assert!(
                    values
                        .as_i32()
                        .unwrap()
                        .iter()
                        .copied()
                        .eq(batch.entry_range().map(expected))
                );
            }
            assert_eq!(reader.next_entry(), ENTRIES);
        }
    }
}

#[test]
fn validates_metadata_association_even_when_the_envelope_checksum_matches() {
    for (envelope, association) in [("footer ", 16), ("list ", 8)] {
        let (offset, stored) = RAW.location(envelope);
        let mut bytes = RAW.bytes.to_vec();
        let (body, seal) = bytes[offset..offset + stored].split_at_mut(stored - 8);
        body[association] ^= 1;
        seal.copy_from_slice(&xxh3_64(body).to_le_bytes());
        let file = open(&bytes);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let error = match file.open_rntuple(&key) {
            Err(error) => error,
            Ok(ntuple) => {
                let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
                let prepared = ntuple.prepare(&field).unwrap();
                let mut reader = prepared.reader(0..1, 1, 4).unwrap();
                let error = reader.try_next_batch().err().unwrap();
                assert_eq!(reader.next_entry(), 0);
                error
            }
        };
        assert_eq!(error.kind, ErrorKind::Malformed);
        assert_eq!(
            error.context,
            "RNTuple envelope does not match its header checksum"
        );
    }
}

#[test]
fn checks_selected_compressed_page_integrity_without_reading_unselected_pages() {
    for profile in [ZLIB, LZ4, ZSTD, XZ]
        .into_iter()
        .filter(|profile| profile.enabled)
    {
        let (offset, stored) = profile.location("page 1 64 64 ");
        for repair_seal in [false, true] {
            let mut bytes = profile.bytes.to_vec();
            let (body, seal) = bytes[offset..offset + stored + 8].split_at_mut(stored);
            body[2] ^= 1;
            if repair_seal {
                seal.copy_from_slice(&xxh3_64(body).to_le_bytes());
            }
            let file = RootFile::from_source(
                TracedSource {
                    input: MemorySource::new(bytes.as_slice()),
                    fetched: RefCell::default(),
                },
                ReadOptions::with_budget(BUDGET).unwrap(),
            )
            .unwrap();
            let keys = file.key_catalog();
            let ntuple = file
                .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
                .unwrap();
            let selected = ntuple.schema().field_named(b"value").unwrap().unwrap();
            let prepared = ntuple.prepare(&selected).unwrap();
            let batch = prepared
                .reader(60..70, 10, 40)
                .unwrap()
                .try_next_batch()
                .unwrap()
                .unwrap();
            assert!(
                batch
                    .column(&selected)
                    .unwrap()
                    .as_i32()
                    .unwrap()
                    .iter()
                    .copied()
                    .eq((60..70).map(value))
            );
            assert!(file.source().fetched.borrow().iter().all(
                |read| read.end <= offset as u64 || (offset + stored + 8) as u64 <= read.start
            ));

            let damaged = ntuple.schema().field_named(b"other").unwrap().unwrap();
            let prepared = ntuple.prepare(&damaged).unwrap();
            let mut reader = prepared.reader(60..70, 10, 40).unwrap();
            let error = reader.try_next_batch().err().unwrap();
            assert_eq!(error.kind, ErrorKind::Malformed);
            assert_eq!(error.offset, offset as u64);
            if repair_seal {
                assert!(error.context.ends_with("compression method"));
            } else {
                assert_eq!(error.context, "RNTuple sealed page checksum mismatch");
            }
            assert_eq!(reader.next_entry(), 60);
        }
    }
}

#[cfg(feature = "zlib")]
#[test]
fn rejects_an_expanding_block_in_an_otherwise_shrinking_sealed_page() {
    use std::io::Write;

    let (offset, size) = RAW.location("page 0 0 64 ");
    let raw = &RAW.bytes[offset..offset + size];
    let mut framed = Vec::new();
    for chunk in [&raw[..size - 1], &raw[size - 1..]] {
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(chunk).unwrap();
        let compressed = encoder.finish().unwrap();
        framed.extend_from_slice(b"ZL\x08");
        framed.extend_from_slice(&(compressed.len() as u32).to_le_bytes()[..3]);
        framed.extend_from_slice(&(chunk.len() as u32).to_le_bytes()[..3]);
        framed.extend_from_slice(&compressed);
    }
    let mut bytes = RAW.bytes.to_vec();
    assert!(framed.len() < size);
    bytes[offset..offset + framed.len()].copy_from_slice(&framed);
    bytes[offset + framed.len()..offset + framed.len() + 8]
        .copy_from_slice(&xxh3_64(&framed).to_le_bytes());

    let (list, length) = RAW.location("list ");
    let (body, seal) = bytes[list..list + length].split_at_mut(length - 8);
    let mut location = [0; 16];
    location[..4].copy_from_slice(&(-64i32).to_le_bytes());
    location[4..8].copy_from_slice(&(size as u32).to_le_bytes());
    location[8..].copy_from_slice(&(offset as u64).to_le_bytes());
    let match_at = body
        .windows(location.len())
        .position(|window| window == location)
        .unwrap();
    body[match_at + 4..match_at + 8].copy_from_slice(&(framed.len() as u32).to_le_bytes());
    seal.copy_from_slice(&xxh3_64(body).to_le_bytes());

    let file = open(&bytes);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
    let prepared = ntuple.prepare(&field).unwrap();
    let mut reader = prepared.reader(0..1, 1, 4).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Malformed);
    assert_eq!(
        error.context,
        "RNTuple compression block does not reduce size"
    );
    assert_eq!(reader.next_entry(), 0);
}

#[cfg(feature = "zlib")]
#[test]
fn charges_compressed_page_workspace_and_can_retry_without_advancing() {
    let file = open(ZLIB.bytes);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
    let prepared = ntuple.prepare(&field).unwrap();
    let mut reader = prepared.reader(0..160, 80, 320).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    let retained = file.accounting().retained_bytes;
    let budget = file.memory_budget();
    budget.set_limit(retained + 24 * 1024).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(error.context, "ROOT zlib decoder workspace");
    assert_eq!(reader.next_entry(), 80);
    assert_eq!(file.accounting().retained_bytes, retained);
    budget.set_limit(BUDGET).unwrap();
    let second = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(second.entry_range(), 80..160);
    assert!(
        first
            .column(&field)
            .unwrap()
            .as_i32()
            .unwrap()
            .iter()
            .copied()
            .eq((0..80).map(value))
    );
    assert!(
        second
            .column(&field)
            .unwrap()
            .as_i32()
            .unwrap()
            .iter()
            .copied()
            .eq((80..160).map(value))
    );
}
