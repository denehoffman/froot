use froot::io::MemorySource;
use froot::{ReadOptions, RootFile};

const EVENTS: &[u8] = include_bytes!("fixtures/ttree_zstd/events.root");
#[cfg(feature = "zstd")]
const CHECKSUMMED: &[u8] = include_bytes!("fixtures/ttree_zstd/events-checksummed.root");

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(30_000_000).unwrap(),
    )
    .unwrap()
}

#[cfg(feature = "zstd")]
#[test]
fn reads_root_zstandard_keys_values_and_basket_frame_boundary() {
    use froot::DecoderRegistry;

    for bytes in [EVENTS, CHECKSUMMED] {
        let file = open(bytes);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        assert!(key.record_bytes() - u32::from(key.key_bytes()) < key.object_bytes());
        let tree = file.open_tree(&key).unwrap();
        assert_eq!(tree.entries(), 4_200_128);
        let field = tree.schema().field_named(b"value").unwrap().unwrap();
        let plan = tree.prepare(&field).unwrap();
        let range = 4_194_429..4_194_435;
        let mut reader = plan.reader(range.clone(), 6, 24).unwrap();
        let batch = reader.try_next_batch().unwrap().unwrap();
        assert_eq!(batch.entry_range(), range);
        assert_eq!(
            batch.column(&field).unwrap().as_i32().unwrap(),
            [5, 6, 7, -8, -7, -6]
        );
        assert!(reader.try_next_batch().unwrap().is_none());

        let registry = DecoderRegistry::standard();
        for name in [b"description".as_slice(), b"tiny"] {
            let key = keys.key_latest(name).unwrap().unwrap();
            let plan = file.prepare_object(&key, &registry).unwrap();
            let object = file.load_object(&plan).unwrap();
            let field = object.schema().field_named(b"value").unwrap().unwrap();
            let actual = object.record().bytes(&field).unwrap();
            let expected = if name == b"tiny" {
                b"raw".to_vec()
            } else {
                b"A\0\x80\xffZ".iter().copied().cycle().take(8192).collect()
            };
            assert_eq!(actual, expected);
        }
    }
}

#[cfg(feature = "zstd")]
mod enabled {
    use super::*;
    use froot::ErrorKind;

    // Physical basket locations recorded by the pinned producer verifier.
    const LARGE_BASKET: usize = 380;
    const CHECKSUMMED_LARGE_BASKET: usize = 384;

    fn key_body(bytes: &[u8], position: usize) -> usize {
        position
            + usize::from(u16::from_be_bytes(
                bytes[position + 14..][..2].try_into().unwrap(),
            ))
    }

    fn block_length(bytes: &[u8], header: usize) -> usize {
        let [a, b, c] = bytes[header + 3..][..3].try_into().unwrap();
        u32::from_le_bytes([a, b, c, 0]) as usize
    }

    #[test]
    fn rejects_a_corrupt_frame_checksum_or_trailing_frame_bytes_without_a_partial_batch() {
        let first = key_body(CHECKSUMMED, CHECKSUMMED_LARGE_BASKET);
        let first_length = block_length(CHECKSUMMED, first);
        let second = first + 9 + first_length;
        assert_eq!(&CHECKSUMMED[second..][..3], b"ZS\x01");
        assert_ne!(CHECKSUMMED[second + 13] & 4, 0);
        let second_length = block_length(CHECKSUMMED, second);
        let mut corrupt = CHECKSUMMED.to_vec();
        corrupt[second + 9 + second_length - 1] ^= 1;

        // The ROOT block extents still add up, but frame one now has an extra
        // byte after its checksum. Shift the second ROOT header by one byte.
        let mut trailing = CHECKSUMMED.to_vec();
        trailing.copy_within(second..second + 9, second + 1);
        trailing[first + 3..first + 6]
            .copy_from_slice(&(first_length as u32 + 1).to_le_bytes()[..3]);
        trailing[second + 4..second + 7]
            .copy_from_slice(&(second_length as u32 - 1).to_le_bytes()[..3]);
        for (bytes, context, offset) in [
            (
                corrupt,
                "ROOT Zstandard frame checksum mismatch",
                second + 9,
            ),
            (
                trailing,
                "incomplete ROOT Zstandard frame or invalid extent",
                first + 9,
            ),
        ] {
            let file = open(&bytes);
            let keys = file.key_catalog();
            let key = keys.key_latest(b"events").unwrap().unwrap();
            let tree = file.open_tree(&key).unwrap();
            let field = tree.schema().field_named(b"value").unwrap().unwrap();
            let plan = tree.prepare(&field).unwrap();
            let mut reader = plan.reader(126..132, 2, 8).unwrap();
            let previous = reader.try_next_batch().unwrap().unwrap();
            let before = file.accounting().retained_bytes;
            let error = reader.try_next_batch().err().unwrap();
            assert_eq!(error.kind, ErrorKind::Malformed);
            assert_eq!(error.context, context);
            assert_eq!(error.offset, offset as u64);
            let attributed = error.read_context.unwrap();
            assert_eq!(attributed.dataset_key_offset, key.offset());
            assert_eq!(attributed.entries, Some(128..130));
            assert_eq!(file.accounting().retained_bytes, before);
            assert!(reader.try_next_batch().unwrap().is_none());
            assert_eq!(previous.column(&field).unwrap().as_i32().unwrap(), [6, 7]);
        }
    }

    #[test]
    fn rejects_invalid_root_block_headers_and_decoded_lengths() {
        let file = open(EVENTS);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let start = key_body(EVENTS, key.offset() as usize);
        let decoded = key.object_bytes();
        let stored = block_length(EVENTS, start) as u32;
        for (at, bytes, context) in [
            (2, vec![2], "invalid ROOT Zstandard compression method"),
            (3, vec![8, 0, 0], "invalid ROOT Zstandard block lengths"),
            (
                3,
                (stored + 1).to_le_bytes()[..3].to_vec(),
                "ROOT Zstandard block exceeds stored extent",
            ),
            (
                6,
                (decoded + 1).to_le_bytes()[..3].to_vec(),
                "ROOT compression block exceeds declared output extent",
            ),
            (
                6,
                (decoded - 1).to_le_bytes()[..3].to_vec(),
                "ROOT compression blocks do not cover the declared output extent",
            ),
            (
                9,
                vec![0x50, 0x2a, 0x4d, 0x18],
                "invalid ROOT Zstandard frame magic",
            ),
        ] {
            let mut sample = EVENTS.to_vec();
            sample[start + at..][..bytes.len()].copy_from_slice(&bytes);
            let file = open(&sample);
            let keys = file.key_catalog();
            let key = keys.key_latest(b"events").unwrap().unwrap();
            let before = file.accounting().retained_bytes;
            let error = file.open_tree(&key).err().unwrap();
            assert_eq!(error.kind, ErrorKind::Malformed);
            assert_eq!(error.context, context);
            assert_eq!(file.accounting().retained_bytes, before);
        }
    }

    #[test]
    fn native_workspace_refusal_releases_the_owner_budget_and_allows_retry() {
        let file = open(EVENTS);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let budget = file.memory_budget();
        let opening = budget.snapshot();
        budget.set_limit(opening.retained_bytes + 4000).unwrap();
        let error = file.open_tree(&key).err().unwrap();
        assert_eq!(error.kind, ErrorKind::ResourceLimit);
        assert_eq!(error.context, "ROOT Zstandard native workspace");
        assert_eq!(budget.snapshot().retained_bytes, opening.retained_bytes);

        budget.set_limit(opening.limit_bytes).unwrap();
        let tree = file.open_tree(&key).unwrap();
        let field = tree.schema().field_named(b"value").unwrap().unwrap();
        let plan = tree.prepare(&field).unwrap();
        let mut reader = plan.reader(126..132, 2, 8).unwrap();
        let previous = reader.try_next_batch().unwrap().unwrap();
        assert_eq!(previous.column(&field).unwrap().as_i32().unwrap(), [6, 7]);
        let before = budget.snapshot().retained_bytes;
        let decoded = u32::from_be_bytes(EVENTS[LARGE_BASKET + 6..][..4].try_into().unwrap());
        let limit = before + u64::from(decoded) + 300_000;
        budget.set_limit(limit).unwrap();
        let error = reader.try_next_batch().err().unwrap();
        assert_eq!(error.kind, ErrorKind::ResourceLimit);
        assert_eq!(error.context, "ROOT Zstandard native workspace");
        assert!(error.requested_bytes > limit);
        let after = budget.snapshot();
        assert_eq!(after.retained_bytes, before);
        assert!(after.peak_bytes > before + u64::from(decoded) + 50_000);
        assert!(after.peak_bytes <= limit);

        budget.set_limit(opening.limit_bytes).unwrap();
        let batch = reader.try_next_batch().unwrap().unwrap();
        assert_eq!(batch.entry_range(), 128..130);
        assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), [-8, -7]);
    }
}

#[cfg(not(feature = "zstd"))]
#[test]
fn zstandard_keys_are_discoverable_with_the_codec_disabled() {
    use froot::{DecoderRegistry, ErrorKind};

    let file = open(EVENTS);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let baseline = file.accounting().retained_bytes;
    let error = file
        .open_tree(&key)
        .err()
        .expect("Zstandard feature is disabled");
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.context, "ROOT Zstandard feature is disabled");
    assert_eq!(error.offset, key.offset() + u64::from(key.key_bytes()));
    let tiny = keys.key_latest(b"tiny").unwrap().unwrap();
    let error = file
        .prepare_object(&tiny, &DecoderRegistry::standard())
        .err()
        .unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.context, "ROOT Zstandard feature is disabled");
    assert_eq!(file.accounting().retained_bytes, baseline);
}
