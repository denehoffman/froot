use froot::io::MemorySource;
use froot::{ReadOptions, RootFile};

const KEYS: &[u8] = include_bytes!("fixtures/root_keys/keys.root");
const NESTED: &[u8] = include_bytes!("fixtures/root_keys/directories.root");

fn options() -> ReadOptions {
    ReadOptions::with_budget(32_768).unwrap()
}

#[test]
fn directory_lookup_selects_latest_or_exact_stored_cycle() {
    let file = RootFile::from_source(MemorySource::new(KEYS), options()).unwrap();
    let root = file.root_directory();
    let latest = root.key_latest(b"same").unwrap().unwrap();
    assert_eq!(latest.cycle(), 2);
    assert_eq!(latest.title(), b"second title");
    assert!(latest.is_kept());
    let first = root.key_exact(b"same", 1).unwrap().unwrap();
    assert_eq!(first.title(), b"first title");
    assert!(root.key_exact(b"same", 3).unwrap().is_none());
    assert!(root.key_latest(b"missing").unwrap().is_none());
    assert!(root.key_exact(b"same", 0).is_err());
    assert!(root.key_exact(b"same", -1).is_err());
}

#[test]
fn navigate_nested_directories_without_decoding_other_payloads() {
    let file = RootFile::from_source(MemorySource::new(NESTED), options()).unwrap();
    let root = file.root_directory();
    assert_eq!(root.keys().len(), 6);
    let nested_key = root.key_latest(b"nested").unwrap().unwrap();
    assert_eq!(nested_key.class_name(), b"TDirectory");
    let nested = root.open_directory(&nested_key).unwrap();
    assert_eq!(nested.keys().len(), 3);
    let same = nested.key_latest(b"same").unwrap().unwrap();
    assert_eq!(same.title(), b"nested value");
    assert!(nested.key_exact(b"same", 2).unwrap().is_none());
    let deep_key = nested.key_latest(b"deep").unwrap().unwrap();
    let deep = nested.open_directory(&deep_key).unwrap();
    assert_eq!(
        deep.key_latest(b"leaf").unwrap().unwrap().title(),
        b"deep value"
    );
    assert!(root.key_latest(b"nested/deep/leaf").unwrap().is_none());
    let empty_key = nested.key_latest(b"empty").unwrap().unwrap();
    let before_empty = file.accounting().retained_bytes;
    let empty = nested.open_directory(&empty_key).unwrap();
    assert_eq!(empty.keys().len(), 0);
    assert!(file.accounting().retained_bytes > before_empty);
    drop(empty);
    assert_eq!(file.accounting().retained_bytes, before_empty);
}

#[test]
fn literal_name_bytes_and_raw_key_properties_remain_separate() {
    let file = RootFile::from_source(MemorySource::new(NESTED), options()).unwrap();
    let root = file.root_directory();
    let literal = root.key_latest(b"literal/slash;7").unwrap().unwrap();
    assert_eq!(literal.name(), b"literal/slash;7");
    assert_eq!(literal.title(), b"literal raw title");
    assert_eq!(literal.cycle(), 1);
    assert_eq!(literal.key_version(), 4);
    assert_eq!(literal.parent_offset(), root.offset());
    assert_eq!(literal.raw_header().len(), usize::from(literal.key_bytes()));
    assert!(root.key_latest(b"literal/slash").unwrap().is_none());
    let invalid_utf8 = root.key_latest(b"bytes_\xff").unwrap().unwrap();
    assert_eq!(invalid_utf8.name(), b"bytes_\xff");
    assert!(std::str::from_utf8(invalid_utf8.name()).is_err());
    let kept = root.key_latest(b"same").unwrap().unwrap();
    assert_eq!(kept.stored_cycle(), -2);
    assert_eq!(kept.cycle(), 2);
}

#[test]
fn keys_are_checked_against_both_file_and_directory_owners() {
    use froot::ErrorKind;
    let first = RootFile::from_source(MemorySource::new(NESTED), options()).unwrap();
    let second = RootFile::from_source(MemorySource::new(NESTED), options()).unwrap();
    let root = first.root_directory();
    let foreign_root = second.root_directory();
    let foreign = foreign_root.key_latest(b"nested").unwrap().unwrap();
    assert_eq!(
        root.open_directory(&foreign).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    let nested_key = root.key_latest(b"nested").unwrap().unwrap();
    let nested = root.open_directory(&nested_key).unwrap();
    let deep_key = nested.key_latest(b"deep").unwrap().unwrap();
    assert_eq!(
        root.open_directory(&deep_key).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    assert_eq!(
        nested.open_directory(&nested_key).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    let unavailable = root.key_latest(b"unavailable").unwrap().unwrap();
    assert_eq!(unavailable.class_name(), b"TH1D");
    assert_eq!(
        root.open_directory(&unavailable).err().unwrap().kind,
        ErrorKind::Unsupported
    );
}

#[test]
fn directory_indexes_share_one_budget_and_release_storage_for_retry() {
    use froot::ErrorKind;
    let probe = RootFile::from_source(MemorySource::new(NESTED), options()).unwrap();
    let probe_root = probe.root_directory();
    let probe_key = probe_root.key_latest(b"nested").unwrap().unwrap();
    let base = probe.accounting().retained_bytes;
    let child = probe_root.open_directory(&probe_key).unwrap();
    assert!(probe.accounting().retained_bytes > base);
    let required = probe.accounting().peak_bytes;
    drop(child);
    assert_eq!(probe.accounting().retained_bytes, base);

    let file = RootFile::from_source(
        MemorySource::new(NESTED),
        ReadOptions::with_budget(required).unwrap(),
    )
    .unwrap();
    let root = file.root_directory();
    let key = root.key_latest(b"nested").unwrap().unwrap();
    let first = root.open_directory(&key).unwrap();
    let live = file.accounting().retained_bytes;
    assert_eq!(
        root.open_directory(&key).err().unwrap().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(file.accounting().retained_bytes, live);
    assert!(file.accounting().peak_bytes <= file.accounting().limit_bytes);
    drop(first);
    assert_eq!(file.accounting().retained_bytes, base);
    assert!(root.open_directory(&key).is_ok());
}

#[test]
fn child_directory_remains_usable_after_its_parent_view_is_dropped() {
    let file = RootFile::from_source(MemorySource::new(NESTED), options()).unwrap();
    let root = file.root_directory();
    let nested_key = root.key_latest(b"nested").unwrap().unwrap();
    let nested = root.open_directory(&nested_key).unwrap();
    let deep_key = nested.key_latest(b"deep").unwrap().unwrap();
    let deep = nested.open_directory(&deep_key).unwrap();
    let before = file.accounting().retained_bytes;
    drop(nested);
    assert!(file.accounting().retained_bytes < before);
    assert_eq!(
        deep.key_latest(b"leaf").unwrap().unwrap().title(),
        b"deep value"
    );
}

#[test]
fn malformed_or_unsupported_children_do_not_hide_independent_descriptors() {
    use froot::ErrorKind;
    // Manifest-derived offsets for the pinned nested directory and its index.
    for (offset, value, expected) in [
        (1359 + 61, &6u16.to_be_bytes()[..], ErrorKind::Unsupported),
        (
            1359 + 61 + 18,
            &0u32.to_be_bytes()[..],
            ErrorKind::Malformed,
        ),
        (
            1359 + 61 + 26,
            &u32::MAX.to_be_bytes()[..],
            ErrorKind::Malformed,
        ),
        (
            11739 + 61,
            &u32::MAX.to_be_bytes()[..],
            ErrorKind::Malformed,
        ),
        (
            11739 + 65 + 22,
            &0u32.to_be_bytes()[..],
            ErrorKind::Malformed,
        ),
        (1359 + 27, b"X".as_slice(), ErrorKind::Malformed),
    ] {
        let mut bytes = NESTED.to_vec();
        bytes[offset..offset + value.len()].copy_from_slice(value);
        let file = RootFile::from_source(MemorySource::new(bytes), options()).unwrap();
        let base = file.accounting().retained_bytes;
        let root = file.root_directory();
        assert_eq!(root.keys().len(), 6);
        let key = root.key_latest(b"nested").unwrap().unwrap();
        assert_eq!(
            root.open_directory(&key).err().unwrap().kind,
            expected,
            "mutation at {offset}"
        );
        assert_eq!(file.accounting().retained_bytes, base);
        assert_eq!(
            root.key_latest(b"same").unwrap().unwrap().title(),
            b"root second"
        );
    }
}

#[test]
fn lookup_and_raw_properties_require_no_hidden_source_reads() {
    use froot::io::ByteSource;
    use std::{cell::Cell, io};
    struct GatedSource {
        deny: Cell<bool>,
    }
    impl ByteSource for GatedSource {
        fn len(&self) -> u64 {
            NESTED.len() as u64
        }
        fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
            if self.deny.get() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            MemorySource::new(NESTED).read_exact_at(offset, dst)
        }
    }
    let file = RootFile::from_source(
        GatedSource {
            deny: Cell::new(false),
        },
        options(),
    )
    .unwrap();
    file.source().deny.set(true);
    let root = file.root_directory();
    let key = root.key_latest(b"nested").unwrap().unwrap();
    assert_eq!(key.class_name(), b"TDirectory");
    assert_eq!(key.key_version(), 4);
    assert_eq!(key.raw_header().len(), 61);
    assert_eq!(
        root.key_exact(b"same", 1).unwrap().unwrap().title(),
        b"root first"
    );
    assert_eq!(root.keys().count(), 6);
    let before = file.accounting().retained_bytes;
    let error = root.open_directory(&key).err().unwrap();
    assert_eq!(error.offset, key.offset());
    assert!(std::error::Error::source(&error).is_some());
    assert_eq!(file.accounting().retained_bytes, before);
}

#[test]
fn failed_directory_index_io_publishes_no_partial_view_and_releases_charge() {
    use froot::{ErrorKind, io::ByteSource};
    use std::io;
    struct TruncatedChild;
    impl ByteSource for TruncatedChild {
        fn len(&self) -> u64 {
            NESTED.len() as u64
        }
        fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
            if offset == 11739 {
                dst[..4].copy_from_slice(&NESTED[11739..11743]);
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            MemorySource::new(NESTED).read_exact_at(offset, dst)
        }
    }
    let file = RootFile::from_source(TruncatedChild, options()).unwrap();
    let before = file.accounting().retained_bytes;
    let root = file.root_directory();
    let key = root.key_latest(b"nested").unwrap().unwrap();
    let error = root.open_directory(&key).err().unwrap();
    assert_eq!(error.kind, ErrorKind::Io);
    assert_eq!(error.offset, 11739);
    assert_eq!(error.requested_bytes, 232);
    assert_eq!(file.accounting().retained_bytes, before);
    assert_eq!(root.keys().count(), 6);
}

#[test]
fn ambiguous_duplicate_selected_cycles_are_not_arbitrarily_chosen() {
    use froot::ErrorKind;
    let mut bytes = NESTED.to_vec();
    bytes[11313 + 80 + 50 + 16..11313 + 80 + 50 + 18].copy_from_slice(&2i16.to_be_bytes());
    let file = RootFile::from_source(MemorySource::new(bytes), options()).unwrap();
    let root = file.root_directory();
    assert_eq!(
        root.key_latest(b"same").unwrap_err().kind,
        ErrorKind::Malformed
    );
    assert_eq!(
        root.key_exact(b"same", 2).unwrap_err().kind,
        ErrorKind::Malformed
    );
}

#[test]
fn a_kept_directory_index_key_can_open_its_physical_directory_record() {
    let mut bytes = NESTED.to_vec();
    // ROOT records KEEP in the directory index; the physical key retains cycle 1.
    bytes[11678 + 16..11678 + 18].copy_from_slice(&(-1i16).to_be_bytes());
    let file = RootFile::from_source(MemorySource::new(bytes), options()).unwrap();
    let root = file.root_directory();
    let key = root.key_latest(b"nested").unwrap().unwrap();
    assert!(key.is_kept());
    assert_eq!(key.cycle(), 1);
    let nested = root.open_directory(&key).unwrap();
    assert_eq!(
        nested.key_latest(b"same").unwrap().unwrap().title(),
        b"nested value"
    );
}

#[test]
fn latest_cycle_ambiguity_is_independent_of_inventory_order() {
    use froot::ErrorKind;
    let original = RootFile::from_source(MemorySource::new(KEYS), options()).unwrap();
    let header = original.keys().next().unwrap().unwrap().raw_header();
    // Traceable index mutation: reuse a valid descriptor, replace only the
    // cycle fields and count/length declarations, and vary its inventory order.
    for cycles in [[1i16, 1, 2], [2, 1, 1]] {
        let mut bytes = KEYS.to_vec();
        let list_bytes = 61 + 4 + 3 * header.len();
        bytes[190 + 10..190 + 14].copy_from_slice(&(list_bytes as u32).to_be_bytes());
        bytes[11199..11199 + 4].copy_from_slice(&(list_bytes as u32).to_be_bytes());
        bytes[11199 + 6..11199 + 10].copy_from_slice(&((list_bytes - 61) as u32).to_be_bytes());
        bytes[11199 + 61..11199 + 65].copy_from_slice(&3u32.to_be_bytes());
        for (index, cycle) in cycles.into_iter().enumerate() {
            let start = 11199 + 65 + index * header.len();
            bytes[start..start + header.len()].copy_from_slice(header);
            bytes[start + 16..start + 18].copy_from_slice(&cycle.to_be_bytes());
        }
        let file = RootFile::from_source(MemorySource::new(bytes), options()).unwrap();
        let root = file.root_directory();
        assert_eq!(
            root.key_latest(b"same").unwrap().unwrap().cycle(),
            2,
            "order {cycles:?}"
        );
        assert_eq!(
            root.key_exact(b"same", 1).unwrap_err().kind,
            ErrorKind::Malformed
        );
    }
}
