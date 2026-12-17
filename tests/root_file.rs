use froot::io::MemorySource;
use froot::{ReadOptions, RootFile};

const FIXTURE: &[u8] = include_bytes!("fixtures/root_keys/keys.root");

fn options() -> ReadOptions {
    ReadOptions::with_budget(16_384).unwrap()
}

#[test]
fn caller_can_supply_a_borrowed_or_boxed_byte_source_trait_object() {
    use froot::io::ByteSource;
    let source = MemorySource::new(FIXTURE);
    let borrowed: &dyn ByteSource = &source;
    assert_eq!(
        RootFile::from_source(borrowed, options())
            .unwrap()
            .keys()
            .len(),
        4
    );
    let boxed: Box<dyn ByteSource> = Box::new(source);
    assert_eq!(
        RootFile::from_source(boxed, options())
            .unwrap()
            .keys()
            .len(),
        4
    );
}

#[test]
fn kept_keys_preserve_positive_cycle_numbers_and_the_keep_flag() {
    let mut bytes = FIXTURE.to_vec();
    bytes[11199 + 65 + 16..11199 + 65 + 18].copy_from_slice(&(-2i16).to_be_bytes());
    let file = RootFile::from_source(MemorySource::new(bytes), options()).unwrap();
    let key = file.keys().next().unwrap().unwrap();
    assert_eq!(key.cycle(), 2);
    assert!(key.is_kept());
    assert!(!file.keys().nth(1).unwrap().unwrap().is_kept());
}

#[test]
fn inspect_pinned_root_key_descriptors_from_memory() {
    let file = RootFile::from_source(
        MemorySource::new(FIXTURE),
        ReadOptions::with_budget(16_384).unwrap(),
    )
    .unwrap();
    assert_eq!(file.version(), 64004);
    assert!(file.keys().next().unwrap().unwrap().is_kept());
    let keys: Vec<_> = file
        .keys()
        .map(|key| {
            let key = key.unwrap();
            (
                key.name().to_vec(),
                key.title().to_vec(),
                key.class_name().to_vec(),
                key.cycle(),
            )
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            (
                b"same".to_vec(),
                b"second title".to_vec(),
                b"TNamed".to_vec(),
                2
            ),
            (
                b"same".to_vec(),
                b"first title".to_vec(),
                b"TNamed".to_vec(),
                1
            ),
            (
                b"histogram".to_vec(),
                b"unsupported payload remains discoverable".to_vec(),
                b"TH1D".to_vec(),
                1
            ),
            (
                b"long_title".to_vec(),
                vec![b'x'; 300],
                b"TNamed".to_vec(),
                1
            ),
        ]
    );
}

#[test]
fn invalid_root_record_is_rejected_before_key_discovery() {
    let mut bytes = FIXTURE.to_vec();
    bytes[100..104].copy_from_slice(&0u32.to_be_bytes());
    assert!(RootFile::from_source(MemorySource::new(bytes), options()).is_err());
}

#[test]
fn local_and_caller_provided_sources_expose_the_same_inventory() {
    use froot::io::{ByteSource, CursorSource};
    use std::{cell::RefCell, io::Cursor};
    // An externally implemented non-Sync source is usable by the sequential owner.
    struct CallerSource(RefCell<CursorSource<Cursor<&'static [u8]>>>);
    impl ByteSource for CallerSource {
        fn len(&self) -> u64 {
            self.0.borrow().len()
        }
        fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> std::io::Result<()> {
            self.0.borrow().read_exact_at(offset, dst)
        }
    }
    let caller = RootFile::from_source(
        CallerSource(RefCell::new(
            CursorSource::new(Cursor::new(FIXTURE)).unwrap(),
        )),
        options(),
    )
    .unwrap();
    let local = RootFile::open(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/root_keys/keys.root"
        ),
        options(),
    )
    .unwrap();
    let expected = [
        (333, 85, 51, 34),
        (250, 83, 50, 33),
        (418, 703, 82, 621),
        (1121, 681, 349, 332),
    ];
    for file_keys in [caller.keys(), local.keys()] {
        let observed: Vec<_> = file_keys
            .map(|key| {
                let key = key.unwrap();
                (
                    key.offset(),
                    key.record_bytes(),
                    key.key_bytes(),
                    key.object_bytes(),
                )
            })
            .collect();
        assert_eq!(observed, expected);
    }
}

#[test]
fn finalized_empty_directory_has_no_keys() {
    let bytes = include_bytes!("fixtures/root_keys/empty.root");
    let file = RootFile::from_source(MemorySource::new(bytes.as_slice()), options()).unwrap();
    assert_eq!(file.keys().len(), 0);
    assert!(file.keys().next().is_none());
}

#[test]
fn metadata_and_workspace_must_fit_one_explicit_owner_budget() {
    use froot::ErrorKind;
    let file = RootFile::from_source(MemorySource::new(FIXTURE), options()).unwrap();
    let accounting = file.accounting();
    assert!(accounting.retained_bytes > 0);
    assert!(accounting.peak_bytes > accounting.retained_bytes);
    assert!(accounting.peak_bytes <= accounting.limit_bytes);
    let exact = ReadOptions::with_budget(accounting.peak_bytes).unwrap();
    assert!(RootFile::from_source(MemorySource::new(FIXTURE), exact).is_ok());
    let small = ReadOptions::with_budget(accounting.peak_bytes - 1).unwrap();
    let error = RootFile::from_source(MemorySource::new(FIXTURE), small)
        .err()
        .unwrap();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(error.context, "root key list and opening workspace");
    assert!(ReadOptions::with_budget(0).is_err());
    assert_eq!(
        RootFile::from_source(
            MemorySource::new(FIXTURE),
            ReadOptions::with_budget(1).unwrap()
        )
        .err()
        .unwrap()
        .kind,
        ErrorKind::ResourceLimit
    );
}

#[test]
fn partial_source_failure_preserves_cause_and_range_without_publishing_keys() {
    use froot::ErrorKind;
    use froot::io::ByteSource;
    use std::io;
    struct FailingSource;
    impl ByteSource for FailingSource {
        fn len(&self) -> u64 {
            FIXTURE.len() as u64
        }
        fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
            if offset == 11199 {
                dst[..4].copy_from_slice(&FIXTURE[offset as usize..offset as usize + 4]);
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "injected truncation",
                ));
            }
            MemorySource::new(FIXTURE).read_exact_at(offset, dst)
        }
    }
    let error = RootFile::from_source(FailingSource, options())
        .err()
        .unwrap();
    assert_eq!(error.kind, ErrorKind::Io);
    assert_eq!(error.offset, 11199);
    assert_eq!(error.requested_bytes, 597);
    assert!(
        std::error::Error::source(&error)
            .unwrap()
            .to_string()
            .contains("injected truncation")
    );
}

#[test]
fn malformed_metadata_never_publishes_a_partial_inventory() {
    use froot::ErrorKind;
    // Traceable mutations of the pinned fixture's wire fields (manifest offsets).
    for (offset, replacement) in [
        (0, b"nope".as_slice()),
        (8, &u32::MAX.to_be_bytes()),               // invalid fBEGIN
        (12, &u32::MAX.to_be_bytes()),              // file extent beyond source
        (190 + 26, &u32::MAX.to_be_bytes()),        // key-list location
        (11199 + 61, &u32::MAX.to_be_bytes()),      // key-list count
        (11199 + 65 + 14, &0u16.to_be_bytes()),     // first key header size
        (11199 + 65 + 16, &i16::MIN.to_be_bytes()), // unrepresentable cycle magnitude
        (11199 + 65 + 18, &u32::MAX.to_be_bytes()), // first key record location
        (11199 + 65 + 22, &0u32.to_be_bytes()),     // foreign directory
        (11199 + 65 + 26, &[255]),                  // truncated extended class string
    ] {
        let mut bytes = FIXTURE.to_vec();
        bytes[offset..offset + replacement.len()].copy_from_slice(replacement);
        let error = RootFile::from_source(MemorySource::new(bytes), options())
            .err()
            .unwrap();
        assert_eq!(
            error.kind,
            ErrorKind::Malformed,
            "mutation at {offset}: {error}"
        );
    }
}

#[test]
fn unsupported_structural_versions_are_explicit() {
    use froot::ErrorKind;
    for (offset, replacement) in [
        (4, &30504u32.to_be_bytes()[..]),
        (4, &40403u32.to_be_bytes()[..]),
        (4, &50999u32.to_be_bytes()[..]),
        (4, &53439u32.to_be_bytes()[..]),
        (4, &64005u32.to_be_bytes()[..]),
        (190, &6u16.to_be_bytes()[..]),
        (11199 + 65 + 4, &5u16.to_be_bytes()[..]),
    ] {
        let mut bytes = FIXTURE.to_vec();
        bytes[offset..offset + replacement.len()].copy_from_slice(replacement);
        let error = RootFile::from_source(MemorySource::new(bytes), options())
            .err()
            .unwrap();
        assert_eq!(error.kind, ErrorKind::Unsupported);
    }
}

#[test]
fn truncated_files_fail_without_panicking() {
    for length in [0, 3, 63, 100, 287, FIXTURE.len() - 1] {
        assert!(
            RootFile::from_source(MemorySource::new(&FIXTURE[..length]), options()).is_err(),
            "length {length}"
        );
    }
}
