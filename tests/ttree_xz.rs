use froot::io::MemorySource;
use froot::{ReadOptions, RootFile};

const EVENTS: &[u8] = include_bytes!("fixtures/ttree_xz/events.root");

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(40_000_000).unwrap(),
    )
    .unwrap()
}

#[cfg(feature = "lzma")]
#[test]
fn reads_root_xz_metadata_payload_and_basket_stream_boundary() {
    use froot::DecoderRegistry;

    let file = open(EVENTS);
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
        let expected = if name == b"tiny" {
            b"raw".to_vec()
        } else {
            b"A\0\x80\xffZ".iter().copied().cycle().take(8192).collect()
        };
        assert_eq!(object.record().bytes(&field).unwrap(), expected);
    }
}

#[cfg(feature = "lzma")]
mod enabled {
    use super::*;
    use froot::ErrorKind;

    // Physical basket location recorded by the pinned producer verifier.
    const LARGE_BASKET: usize = 401;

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
    fn verifies_xz_data_index_footer_and_exact_stream_end_before_publishing() {
        let first = key_body(EVENTS, LARGE_BASKET);
        let first_length = block_length(EVENTS, first);
        let second = first + 9 + first_length;
        assert_eq!(&EVENTS[second..][..3], b"XZ\0");
        let second_length = block_length(EVENTS, second);
        let end = second + 9 + second_length;
        let footer = end - 12;
        assert_eq!(&EVENTS[end - 2..end], b"YZ");
        assert_eq!(EVENTS[end - 3], 1); // ROOT's CRC32 check.
        let backward_size = u32::from_le_bytes(EVENTS[footer + 4..][..4].try_into().unwrap());
        let index = footer - (backward_size as usize + 1) * 4;
        assert_eq!(EVENTS[index], 0);

        for (altered, context, offset) in [
            (
                Some(index - 1),
                "invalid ROOT XZ stream or integrity check",
                second + 9,
            ),
            (
                Some(footer - 1),
                "invalid ROOT XZ stream or integrity check",
                second + 9,
            ),
            (
                Some(footer),
                "invalid ROOT XZ stream or integrity check",
                second + 9,
            ),
            (
                Some(end - 1),
                "invalid ROOT XZ stream or integrity check",
                second + 9,
            ),
            (
                None,
                "incomplete ROOT XZ stream or invalid extent",
                first + 9,
            ),
        ] {
            let mut bytes = EVENTS.to_vec();
            if let Some(altered) = altered {
                bytes[altered] ^= 1;
            } else {
                // Keep valid ROOT extents while moving four bytes into the
                // first block after its complete XZ stream.
                bytes.copy_within(second..second + 9, second + 4);
                bytes[first + 3..first + 6]
                    .copy_from_slice(&(first_length as u32 + 4).to_le_bytes()[..3]);
                bytes[second + 7..second + 10]
                    .copy_from_slice(&(second_length as u32 - 4).to_le_bytes()[..3]);
            }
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
    fn rejects_malformed_root_xz_headers_and_extents() {
        let file = open(EVENTS);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let start = key_body(EVENTS, key.offset() as usize);
        let stored = block_length(EVENTS, start) as u32;
        for (at, bytes, context) in [
            (2, vec![1], "invalid ROOT XZ compression method"),
            (3, vec![31, 0, 0], "invalid ROOT XZ block lengths"),
            (
                3,
                (stored + 1).to_le_bytes()[..3].to_vec(),
                "ROOT XZ block exceeds stored extent",
            ),
            (
                6,
                (key.object_bytes() + 1).to_le_bytes()[..3].to_vec(),
                "ROOT compression block exceeds declared output extent",
            ),
            (
                6,
                (key.object_bytes() - 1).to_le_bytes()[..3].to_vec(),
                "ROOT compression blocks do not cover the declared output extent",
            ),
            (9, vec![0], "invalid ROOT XZ stream magic"),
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
    fn native_xz_allocation_refusal_cleans_up_and_allows_retry() {
        let file = open(EVENTS);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let budget = file.memory_budget();
        let opening = budget.snapshot();

        budget.set_limit(opening.retained_bytes + 1500).unwrap();
        let error = file.open_tree(&key).err().unwrap();
        assert_eq!(error.kind, ErrorKind::ResourceLimit);
        assert_eq!(error.context, "ROOT XZ native workspace");
        assert_eq!(budget.snapshot().retained_bytes, opening.retained_bytes);

        budget.set_limit(opening.retained_bytes + 16_000).unwrap();
        let error = file.open_tree(&key).err().unwrap();
        assert_eq!(error.kind, ErrorKind::ResourceLimit);
        assert_eq!(error.context, "ROOT XZ decoder memory limit");
        assert!(error.requested_bytes > budget.snapshot().limit_bytes);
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
        assert_eq!(error.context, "ROOT XZ native workspace");
        assert!(error.requested_bytes > limit);
        let after = budget.snapshot();
        assert_eq!(after.retained_bytes, before);
        assert!(after.peak_bytes > before + u64::from(decoded));
        assert!(after.peak_bytes <= limit);

        budget.set_limit(opening.limit_bytes).unwrap();
        let batch = reader.try_next_batch().unwrap().unwrap();
        assert_eq!(batch.entry_range(), 128..130);
        assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), [-8, -7]);
    }
}

#[cfg(not(feature = "lzma"))]
#[test]
fn xz_keys_are_discoverable_with_the_codec_disabled() {
    use froot::{DecoderRegistry, ErrorKind};

    let file = open(EVENTS);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let baseline = file.accounting().retained_bytes;
    let error = file.open_tree(&key).err().expect("XZ feature is disabled");
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.context, "ROOT XZ feature is disabled");
    assert_eq!(error.offset, key.offset() + u64::from(key.key_bytes()));
    let tiny = keys.key_latest(b"tiny").unwrap().unwrap();
    let error = file
        .prepare_object(&tiny, &DecoderRegistry::standard())
        .err()
        .unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.context, "ROOT XZ feature is disabled");
    assert_eq!(file.accounting().retained_bytes, baseline);
}
