use froot::io::MemorySource;
use froot::{ErrorKind, ReadOptions, RootFile};

const EVENTS: &[u8] = include_bytes!("fixtures/ttree_lz4/events.root");

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(20_000_000).unwrap(),
    )
    .unwrap()
}

#[cfg(feature = "lz4")]
#[test]
fn reads_root_lz4_metadata_values_and_basket_block_boundary() {
    use froot::DecoderRegistry;

    let file = open(EVENTS);
    let keys = file.key_catalog();
    let tree_key = keys.key_latest(b"events").unwrap().unwrap();
    assert!(tree_key.record_bytes() - u32::from(tree_key.key_bytes()) < tree_key.object_bytes());
    let tree = file.open_tree(&tree_key).unwrap();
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
        let bytes = object.record().bytes(&field).unwrap();
        if name == b"tiny" {
            assert_eq!(bytes, b"raw");
        } else {
            let expected = b"A\0\x80\xffZ"
                .iter()
                .copied()
                .cycle()
                .take(8192)
                .collect::<Vec<_>>();
            assert_eq!(bytes, expected);
        }
    }
}

#[cfg(feature = "lz4")]
mod enabled {
    use super::*;

    // Physical extents recorded by the pinned producer verifier.
    const LARGE_BASKET: usize = 383;
    const SMALL_BASKET_ROWS: u64 = 128;

    fn key_body(bytes: &[u8], seek: usize) -> usize {
        seek + usize::from(u16::from_be_bytes(
            bytes[seek + 14..][..2].try_into().unwrap(),
        ))
    }

    fn block_length(bytes: &[u8], header: usize) -> usize {
        let [a, b, c] = bytes[header + 3..][..3].try_into().unwrap();
        u32::from_le_bytes([a, b, c, 0]) as usize
    }

    #[test]
    fn corrupt_second_block_fails_without_publishing_the_new_batch() {
        let first = key_body(EVENTS, LARGE_BASKET);
        let second = first + 9 + block_length(EVENTS, first);
        assert_eq!(&EVENTS[second..][..3], b"L4\x01");
        let digest = second + 9;
        let compressed = digest + 8;
        let end = second + 9 + block_length(EVENTS, second);

        let mut bad_checksum = EVENTS.to_vec();
        bad_checksum[digest..compressed].reverse();
        let mut bad_payload = EVENTS.to_vec();
        bad_payload[compressed + 5] ^= 0x01;
        let mut corrected_checksum = EVENTS.to_vec();
        corrected_checksum[compressed..][..3].fill(0);
        let hash = xxhash_rust::xxh64::xxh64(&corrected_checksum[compressed..end], 0);
        corrected_checksum[digest..compressed].copy_from_slice(&hash.to_be_bytes());
        let mut incorrect_extent = EVENTS.to_vec();
        // Keep the sum of the advertised decoded block lengths unchanged.
        let size = u32::from_le_bytes([
            EVENTS[second + 6],
            EVENTS[second + 7],
            EVENTS[second + 8],
            0,
        ]);
        incorrect_extent[first + 6] -= 1;
        incorrect_extent[second + 6..second + 9].copy_from_slice(&(size + 1).to_le_bytes()[..3]);
        for (bytes, diagnostic, failure_offset) in [
            (bad_checksum, "ROOT LZ4 XXH64 checksum mismatch", digest),
            (bad_payload, "ROOT LZ4 XXH64 checksum mismatch", digest),
            (
                corrected_checksum,
                "incomplete or invalid ROOT LZ4 block",
                compressed,
            ),
            (
                incorrect_extent,
                "incomplete or invalid ROOT LZ4 block",
                first + 17,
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
            assert_eq!(error.context, diagnostic);
            assert_eq!(error.offset, failure_offset as u64);
            let context = error.read_context.unwrap();
            assert_eq!(context.dataset_key_offset, key.offset());
            assert_eq!(context.entries, Some(128..130));
            assert_eq!(file.accounting().retained_bytes, before);
            assert!(reader.try_next_batch().unwrap().is_none());
            assert_eq!(previous.column(&field).unwrap().as_i32().unwrap(), [6, 7]);
        }
    }

    #[test]
    fn malformed_metadata_checks_the_lz4_header_and_both_extents() {
        let file = open(EVENTS);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let start = key_body(EVENTS, key.offset() as usize);
        let size = block_length(EVENTS, start);
        let expected = key.object_bytes();

        for (at, bytes, diagnostic, offset) in [
            (2, vec![2], "invalid ROOT LZ4 compression method", start),
            (3, vec![8, 0, 0], "invalid ROOT LZ4 block lengths", start),
            (
                3,
                (size as u32 + 1).to_le_bytes()[..3].to_vec(),
                "ROOT LZ4 block exceeds stored extent",
                start,
            ),
            (
                3,
                (size as u32 - 1).to_le_bytes()[..3].to_vec(),
                "truncated ROOT compression header",
                start + 8 + size,
            ),
            (
                6,
                (expected + 1).to_le_bytes()[..3].to_vec(),
                "ROOT compression block exceeds declared output extent",
                start + 9,
            ),
            (
                6,
                (expected - 1).to_le_bytes()[..3].to_vec(),
                "ROOT compression blocks do not cover the declared output extent",
                start,
            ),
        ] {
            let mut fixture = EVENTS.to_vec();
            fixture[start + at..][..bytes.len()].copy_from_slice(&bytes);
            let file = open(&fixture);
            let key = file.key_catalog();
            let key = key.key_latest(b"events").unwrap().unwrap();
            let before = file.accounting().retained_bytes;
            let error = file.open_tree(&key).err().unwrap();
            assert_eq!(error.kind, ErrorKind::Malformed);
            assert_eq!(error.context, diagnostic);
            assert_eq!(error.offset, offset as u64);
            assert_eq!(file.accounting().retained_bytes, before);
        }
    }

    #[test]
    fn lz4_decoded_metadata_and_baskets_use_one_retryable_budget() {
        let file = open(EVENTS);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let budget = file.memory_budget();
        let opening = budget.snapshot();
        budget.set_limit(opening.retained_bytes + 600).unwrap();
        let error = file.open_tree(&key).err().unwrap();
        assert_eq!(error.kind, ErrorKind::ResourceLimit);
        assert_eq!(error.context, "decompressed ROOT record");
        assert_eq!(budget.snapshot().retained_bytes, opening.retained_bytes);
        budget.set_limit(opening.limit_bytes).unwrap();
        let tree = file.open_tree(&key).unwrap();
        let field = tree.schema().field_named(b"value").unwrap().unwrap();
        let plan = tree.prepare(&field).unwrap();
        // The small LZ4 basket and batch fit under a limit smaller than the
        // audited zlib workspace, so LZ4 cannot be charging a zlib decoder.
        let before = budget.snapshot().retained_bytes;
        budget.set_limit(before + 100_000).unwrap();
        let mut reader = plan.reader(126..132, 2, 8).unwrap();
        let previous = reader.try_next_batch().unwrap().unwrap();
        assert_eq!(previous.column(&field).unwrap().as_i32().unwrap(), [6, 7]);
        let before = budget.snapshot().retained_bytes;
        let error = reader.try_next_batch().err().unwrap();
        assert_eq!(error.kind, ErrorKind::ResourceLimit);
        assert_eq!(error.context, "decompressed ROOT record");
        assert_eq!(budget.snapshot().retained_bytes, before);

        budget.set_limit(opening.limit_bytes).unwrap();
        let batch = reader.try_next_batch().unwrap().unwrap();
        assert_eq!(
            batch.entry_range(),
            SMALL_BASKET_ROWS..SMALL_BASKET_ROWS + 2
        );
        assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), [-8, -7]);
    }
}

#[cfg(not(feature = "lz4"))]
#[test]
fn lz4_keys_remain_discoverable_when_the_codec_is_disabled() {
    let file = open(EVENTS);
    let keys = file.key_catalog();
    assert!(keys.key_latest(b"tiny").unwrap().is_some());
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let baseline = file.accounting().retained_bytes;
    let error = file.open_tree(&key).err().expect("LZ4 feature is disabled");
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert!(error.context.contains("LZ4"), "{error}");
    assert_eq!(error.offset, key.offset() + u64::from(key.key_bytes()));
    assert_eq!(file.accounting().retained_bytes, baseline);
    let tiny = keys.key_latest(b"tiny").unwrap().unwrap();
    let error = file
        .prepare_object(&tiny, &froot::DecoderRegistry::standard())
        .err()
        .unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert!(error.context.contains("LZ4"), "{error}");
    assert_eq!(file.accounting().retained_bytes, baseline);
}
