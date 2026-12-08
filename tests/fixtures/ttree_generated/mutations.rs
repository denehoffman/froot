use super::{BUDGET, Random, field, open, tree};
use froot::io::{ByteSource, MemorySource};
use froot::{DecoderRegistry, ErrorKind, ReadOptions, RootFile};
use std::cell::Cell;
use std::fmt::Write;
use std::io;

const SEEDS: [u64; 4] = [1, 9, 44, 0xc0de];
const KEYS: &[u8] = include_bytes!("../root_keys/keys.root");
const PHYSICS: &[u8] = include_bytes!("../physics/physics.root");
const USER_INFO: &[u8] = include_bytes!("../ttree_user_info/events.root");
const COUNTED: &[u8] = include_bytes!("../ttree_counted/events.root");
const CODECS: &[u8] = include_bytes!("../codec_profiles/payloads.root");

struct Trace {
    seed: u64,
    lines: String,
}

impl Trace {
    fn record(&mut self, case: &str, source: &str, offset: usize, change: &str) {
        let seed = self.seed;
        eprintln!("seed={seed:#018x} case={case} fixture={source} offset={offset} change={change}");
        writeln!(
            self.lines,
            "{seed:016x}\t{case}\t{source}\t{offset}\t{change}"
        )
        .unwrap();
    }

    fn replace(
        &mut self,
        case: &str,
        source: &str,
        bytes: &[u8],
        offset: usize,
        value: &[u8],
    ) -> Vec<u8> {
        let mut bytes = bytes.to_vec();
        let mut hex = String::new();
        for byte in value {
            write!(hex, "{byte:02x}").unwrap();
        }
        self.record(case, source, offset, &hex);
        bytes[offset..offset + value.len()].copy_from_slice(value);
        bytes
    }
}

fn catalog_mutations(trace: &mut Trace, random: &mut Random) {
    let options = || ReadOptions::with_budget(BUDGET).unwrap();
    let length = KEYS.len() - 1 - (random.next() % 64) as usize;
    trace.record("truncate-file", "root_keys/keys.root", length, "truncate");
    let error = RootFile::from_source(MemorySource::new(&KEYS[..length]), options())
        .err()
        .unwrap();
    assert_eq!(error.kind, ErrorKind::Malformed);

    // The known first key in the producer's directory list records its seek
    // coordinate here. Put it beyond the declared file extent.
    let seek = (KEYS.len() as u32 + 1 + (random.next() % 1024) as u32).to_be_bytes();
    let bytes = trace.replace(
        "directory-key-seek",
        "root_keys/keys.root",
        KEYS,
        11199 + 65 + 18,
        &seek,
    );
    let error = RootFile::from_source(MemorySource::new(bytes), options())
        .err()
        .unwrap();
    assert_eq!(error.kind, ErrorKind::Malformed);
    assert!(error.context.contains("key"), "{error}");
}

fn version_and_frame_mutations(trace: &mut Trace, random: &mut Random) {
    // The TLorentzVector key starts at 272 with an 80-byte key header.
    let frame = (0x4000_0004u32 + (random.next() % 10) as u32).to_be_bytes();
    let version = (5 + (random.next() % 12) as u16).to_be_bytes();
    for (case, offset, value, kind) in [
        (
            "object-frame-length",
            352,
            frame.as_slice(),
            ErrorKind::Malformed,
        ),
        (
            "object-class-version",
            356,
            version.as_slice(),
            ErrorKind::Unsupported,
        ),
    ] {
        let bytes = trace.replace(case, "physics/physics.root", PHYSICS, offset, value);
        let file = open(&bytes);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"p4").unwrap().unwrap();
        let registry = DecoderRegistry::standard();
        let error = file
            .prepare_object(&key, &registry)
            .and_then(|plan| file.load_object(&plan))
            .err()
            .unwrap();
        assert_eq!(error.kind, kind, "{error}");
        assert_eq!(
            error.object_context().unwrap().key_offset,
            Some(key.offset())
        );
        let sibling = keys.key_latest(b"v3").unwrap().unwrap();
        let plan = file.prepare_object(&sibling, &registry).unwrap();
        assert!(file.load_object(&plan).is_ok());
    }
}

fn invalid_user_info_reference(trace: &mut Trace, random: &mut Random) {
    // The third events link is the alias to the first TNamed. A coordinate
    // outside the TTree's payload cannot identify an earlier object.
    let reference = (0x1_0000 + random.next() as u32 % 512).to_be_bytes();
    let bytes = trace.replace(
        "userinfo-reference",
        "ttree_user_info/events.root",
        USER_INFO,
        3159,
        &reference,
    );
    let file = open(&bytes);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let events = file.open_tree(&key).unwrap();
    let retained = file.accounting().retained_bytes;
    let error = events.load_user_info().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Malformed, "{error}");
    assert_eq!(error.context, "invalid object reference tag");
    assert_eq!(error.element_index(), Some(2));
    assert_eq!(error.read_context.unwrap().dataset_key_offset, key.offset());
    assert_eq!(file.accounting().retained_bytes, retained);
    assert!(tree(&file, b"empty").load_user_info().unwrap().is_some());
}

fn invalid_counted_rows(trace: &mut Trace, random: &mut Random) {
    // The first counter basket starts at 518, and its fixed 70-byte header
    // precedes five big-endian i32 rows. Row zero remains a valid empty row.
    for (case, value, context) in [
        (
            "counted-negative-count",
            -1 - (random.next() % 1024) as i32,
            "invalid counted leaf entry count",
        ),
        (
            "counted-mismatched-count",
            1 + (random.next() % 4) as i32,
            "counted leaf byte extent differs from counter",
        ),
    ] {
        let bytes = trace.replace(
            case,
            "ttree_counted/events.root",
            COUNTED,
            518 + 70 + 4,
            &value.to_be_bytes(),
        );
        let file = open(&bytes);
        let events = tree(&file, b"events");
        let selected = [field(&events, b"ids"), field(&events, b"pairs")];
        let plan = events.prepare_projection(&selected).unwrap();
        let projected_ids = plan.schema().field_named(b"ids").unwrap().unwrap();
        let mut reader = plan.reader(0..events.entries(), 1, 512).unwrap();
        let earlier = reader.try_next_batch().unwrap().unwrap();
        assert_eq!(earlier.entry_range(), 0..1);
        let before = file.accounting().retained_bytes;
        let error = reader.try_next_batch().err().unwrap();
        assert_eq!(error.kind, ErrorKind::Malformed, "{error}");
        assert_eq!(error.context, context);
        assert_eq!(error.read_context.unwrap().entries, Some(1..2));
        assert!(reader.try_next_batch().unwrap().is_none());
        assert_eq!(file.accounting().retained_bytes, before);
        assert!(
            earlier
                .row(0)
                .unwrap()
                .primitive_sequence(&projected_ids)
                .unwrap()
                .is_empty()
        );
    }
}

struct Codec {
    name: &'static str,
    enabled: bool,
    disabled: &'static str,
    corrupted: &'static str,
    basket: usize,
    damage: usize,
}

// Basket coordinates are recorded by the independent mixed-transport producer.
// The changed bytes are respectively the Adler-32 trailer, first XXH64 byte,
// first Zstandard frame magic byte, and last XZ footer magic byte.
const MIXED: &[Codec] = &[
    Codec {
        name: "zlib",
        enabled: cfg!(feature = "zlib"),
        disabled: "ROOT zlib feature is disabled",
        corrupted: "incomplete ROOT zlib stream or invalid Adler-32",
        basket: 222,
        damage: 359,
    },
    Codec {
        name: "lz4",
        enabled: cfg!(feature = "lz4"),
        disabled: "ROOT LZ4 feature is disabled",
        corrupted: "ROOT LZ4 XXH64 checksum mismatch",
        basket: 1206,
        damage: 1286,
    },
    Codec {
        name: "zstd",
        enabled: cfg!(feature = "zstd"),
        disabled: "ROOT Zstandard feature is disabled",
        corrupted: "invalid ROOT Zstandard frame magic",
        basket: 2203,
        damage: 2284,
    },
    Codec {
        name: "lzma",
        enabled: cfg!(feature = "lzma"),
        disabled: "ROOT XZ feature is disabled",
        corrupted: "invalid ROOT XZ stream or integrity check",
        basket: 3173,
        damage: 3369,
    },
];

fn compressed_basket_error(bytes: &[u8], codec: &Codec, kind: ErrorKind, context: &str) {
    let file = open(bytes);
    let keys = file.key_catalog();
    let key = keys.key_latest(codec.name.as_bytes()).unwrap().unwrap();
    let events = file.open_tree(&key).unwrap();
    let plan = events.prepare(&field(&events, b"value")).unwrap();
    let mut reader = plan.reader(0..events.entries(), 4, 16).unwrap();
    let before = file.accounting().retained_bytes;
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, kind, "{error}");
    assert_eq!(error.context, context);
    let read = error.read_context.unwrap();
    assert_eq!(read.entries, Some(0..4));
    assert_eq!(read.dataset_key_offset, key.offset());
    assert!(reader.try_next_batch().unwrap().is_none());
    assert_eq!(file.accounting().retained_bytes, before);
}

fn codec_mutations(trace: &mut Trace, random: &mut Random) {
    for codec in MIXED {
        let key_bytes = u16::from_be_bytes(
            CODECS[codec.basket + 14..codec.basket + 16]
                .try_into()
                .unwrap(),
        );
        let header = codec.basket + usize::from(key_bytes);
        let unknown = [b'?', b'a' + (random.next() % 26) as u8];
        let bytes = trace.replace(
            &format!("{}-transport", codec.name),
            "codec_profiles/payloads.root",
            CODECS,
            header,
            &unknown,
        );
        compressed_basket_error(
            &bytes,
            codec,
            ErrorKind::Unsupported,
            "ROOT compression algorithm",
        );

        let mask = 1 << (random.next() % 8);
        let corrupt = [CODECS[codec.damage] ^ mask];
        let bytes = trace.replace(
            &format!("{}-body", codec.name),
            "codec_profiles/payloads.root",
            CODECS,
            codec.damage,
            &corrupt,
        );
        if codec.enabled {
            compressed_basket_error(&bytes, codec, ErrorKind::Malformed, codec.corrupted);
        } else {
            compressed_basket_error(&bytes, codec, ErrorKind::Unsupported, codec.disabled);
        }
    }
}

struct ShortBasket {
    source: MemorySource<&'static [u8]>,
    active: Cell<bool>,
    position: u64,
    prefix: usize,
}

impl ByteSource for ShortBasket {
    fn len(&self) -> u64 {
        self.source.len()
    }

    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
        let valid_end = offset
            .checked_add(dst.len() as u64)
            .filter(|&end| end <= self.source.len());
        if self.active.get() && valid_end.is_some_and(|end| (offset..end).contains(&self.position))
        {
            let prefix = dst.len().min(self.prefix);
            self.source.read_exact_at(offset, &mut dst[..prefix])?;
            Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "seeded basket short read",
            ))
        } else {
            self.source.read_exact_at(offset, dst)
        }
    }
}

fn interrupted_basket_source(trace: &mut Trace, random: &mut Random) {
    let position = 357;
    let prefix = 1 + (random.next() % 7) as usize;
    trace.record(
        "basket-source-short-read",
        "codec_profiles/payloads.root",
        position,
        &format!("prefix={prefix}"),
    );
    let source = ShortBasket {
        source: MemorySource::new(CODECS),
        active: Cell::new(false),
        position: position as u64,
        prefix,
    };
    let file = RootFile::from_source(&source, ReadOptions::with_budget(BUDGET).unwrap()).unwrap();
    let events = tree(&file, b"zlib");
    let plan = events.prepare(&field(&events, b"value")).unwrap();
    let mut reader = plan.reader(0..events.entries(), 4, 16).unwrap();
    source.active.set(true);
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Io, "{error}");
    assert!((error.offset..error.offset + error.requested_bytes).contains(&(position as u64)));
    let cause = std::error::Error::source(&error)
        .unwrap()
        .downcast_ref::<io::Error>()
        .unwrap();
    assert_eq!(cause.kind(), io::ErrorKind::UnexpectedEof);
    assert_eq!(cause.to_string(), "seeded basket short read");
    assert_eq!(error.read_context.unwrap().entries, Some(0..4));
    assert!(reader.try_next_batch().unwrap().is_none());
}

#[test]
fn seeded_wire_changes_fail_at_the_selected_owner_boundary() {
    let mut trace = Trace {
        seed: 0,
        lines: String::from("seed\tcase\tfixture\toffset\tchange\n"),
    };
    for seed in SEEDS {
        trace.seed = seed;
        let mut random = Random(seed);
        catalog_mutations(&mut trace, &mut random);
        version_and_frame_mutations(&mut trace, &mut random);
        invalid_user_info_reference(&mut trace, &mut random);
        invalid_counted_rows(&mut trace, &mut random);
        codec_mutations(&mut trace, &mut random);
        interrupted_basket_source(&mut trace, &mut random);
    }
    if let Some(directory) = std::env::var_os("FROOT_GENERATED_OUTPUT") {
        std::fs::write(
            std::path::Path::new(&directory).join("mutations.tsv"),
            trace.lines,
        )
        .unwrap();
    }
}
