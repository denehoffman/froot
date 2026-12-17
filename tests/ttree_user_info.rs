use froot::io::{ByteSource, MemorySource};
use froot::{
    DecoderRegistry, ErrorKind, LoadedObject, ObjectAvailability, ReadOptions, RootFile, UserInfo,
};
use std::cell::Cell;
use std::rc::Rc;

const EVENTS: &[u8] = include_bytes!("fixtures/ttree_user_info/events.root");

#[test]
fn opens_trees_that_own_a_nonempty_user_info_list() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(2_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(tree.entries(), 2);
    assert!(tree.schema().field_named(b"x").unwrap().is_some());
}

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(2_000_000).unwrap(),
    )
    .unwrap()
}

fn load<S: ByteSource>(file: &RootFile<S>, name: &[u8]) -> Option<UserInfo> {
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(name).unwrap().unwrap())
        .unwrap();
    tree.load_user_info().unwrap()
}

#[test]
fn user_info_string_map_resolves_shared_values_and_null_links() {
    let bytes = include_bytes!("fixtures/ttree_user_info/string-map.root");
    let file =
        RootFile::from_source(MemorySource::new(bytes.as_slice()), ReadOptions::default()).unwrap();
    let info = file
        .tree("events")
        .unwrap()
        .load_user_info()
        .unwrap()
        .unwrap();
    let entry = info.entry(0).unwrap();
    assert_eq!(entry.name_bytes(), Some(b"PositionToPIDMap".as_slice()));
    let strings = entry.string_map().unwrap();
    assert_eq!(strings.pairs().len(), 3);
    for pair in strings.pairs() {
        match pair.key.unwrap() {
            b"proton" | b"target" => assert_eq!(pair.value, Some(b"2212".as_slice())),
            b"missing" => assert_eq!(pair.value, None),
            _ => panic!("unknown key in string map fixture"),
        }
    }
    let mixed = info.entry(1).unwrap();
    assert!(mixed.string_map().is_none());
    assert!(
        matches!(mixed.object(), ObjectAvailability::Unavailable(value) if value.class_name() == b"TMap")
    );
    let names = info.entry(2).unwrap();
    assert_eq!(names.name_bytes(), Some(b"ParticleNameList".as_slice()));
    let names = names.string_list().unwrap();
    let entries: Vec<_> = names
        .entries()
        .map(|entry| (entry.value.unwrap(), entry.option))
        .collect();
    assert_eq!(
        entries,
        [
            (b"2212".as_slice(), b"first".as_slice()),
            (b"2212", b"again")
        ]
    );
}

fn available(info: &UserInfo, position: usize) -> &LoadedObject {
    let ObjectAvailability::Available(value) = info.entry(position).unwrap().object() else {
        panic!("missing loaded UserInfo target at {position}");
    };
    value
}

fn assert_base(value: &LoadedObject, unique_id: u32, bit: u32) {
    let record = value.record();
    let base = record
        .record(&record.field_named(b"TObject").unwrap().unwrap())
        .unwrap();
    let id = base.field_named(b"fUniqueID").unwrap().unwrap();
    let bits = base.field_named(b"fBits").unwrap().unwrap();
    assert_eq!(base.u32(&id).unwrap(), unique_id);
    assert_ne!(base.u32(&bits).unwrap() & (1 << bit), 0);
}

fn check_list(info: &UserInfo) {
    assert_eq!(info.class().name, b"TList");
    assert_eq!(info.class().version, 5);
    assert_eq!(info.name_bytes(), b"ordered info");
    assert_eq!(info.unique_id(), 712);
    assert_ne!(info.status_bits() & (1 << 17), 0);
    assert_eq!(info.len(), 6);
    assert_eq!(info.entries().len(), 6);
    assert!(info.entry(6).is_none());
    let options = [
        b"first".as_slice(),
        b"text",
        b"alias",
        b"",
        b"unknown",
        b"unknown-alias",
    ];
    for (i, link) in info.entries().enumerate() {
        assert_eq!(link.position(), i);
        if i == 3 {
            let bytes = link.option_bytes();
            assert_eq!(bytes.len(), 260);
            assert_eq!(bytes[0], b'L');
            assert_eq!(bytes[259], 0xfe);
            assert!(bytes[1..259].iter().all(|&byte| byte == b'o'));
        } else {
            assert_eq!(link.option_bytes(), options[i]);
        }
    }
    let first = available(info, 0);
    let alias = available(info, 2);
    let equal = available(info, 3);
    assert!(first.same_instance(alias));
    assert!(!first.same_instance(equal));
    assert!(info.entry(0).unwrap().same_target(info.entry(2).unwrap()));
    assert!(!info.entry(0).unwrap().same_target(info.entry(3).unwrap()));
    for named in [first, equal] {
        assert_eq!(named.source_class().name(), b"TNamed");
        assert_eq!(named.source_class().version(), 1);
        assert_eq!(named.source_class().checksum(), Some(3753331260));
        let record = named.record();
        let name = record.field_named(b"fName").unwrap().unwrap();
        let title = record.field_named(b"fTitle").unwrap().unwrap();
        assert_eq!(record.bytes(&name).unwrap(), b"duplicate");
        assert_eq!(record.bytes(&title).unwrap(), b"title\xff");
        assert_eq!(
            record.utf8(&title).unwrap_err().kind,
            ErrorKind::InvalidRequest
        );
        assert_base(named, 101, 16);
    }
    let text = available(info, 1);
    assert_eq!(text.source_class().name(), b"TObjString");
    assert_eq!(text.source_class().version(), 1);
    let record = text.record();
    assert!(record.field_named(b"fName").unwrap().is_none());
    assert!(record.field_named(b"fTitle").unwrap().is_none());
    let value = record.field_named(b"fString").unwrap().unwrap();
    assert_eq!(record.bytes(&value).unwrap(), b"A\0\x80\xffZ");
    assert_eq!(
        info.entry(1).unwrap().name_bytes(),
        Some(b"A\0\x80\xffZ".as_slice())
    );
    assert_base(text, 202, 18);
    let ObjectAvailability::Unavailable(unknown) = info.entry(4).unwrap().object() else {
        panic!("missing framed unavailable UserInfo target");
    };
    assert_eq!(unknown.class_name(), b"TObject");
    assert_eq!(unknown.class_version(), None);
    assert_eq!(unknown.reason(), "unsupported UserInfo object class");
    assert!(info.entry(4).unwrap().same_target(info.entry(5).unwrap()));
}

#[test]
fn preserves_absence_empty_lists_order_options_and_duplicate_targets() {
    let mut fixtures = vec![EVENTS];
    if cfg!(feature = "zlib") {
        fixtures.push(include_bytes!("fixtures/ttree_user_info/events-zlib.root"));
    }
    for bytes in fixtures {
        let file = open(bytes);
        assert!(load(&file, b"absent").is_none());
        let empty = load(&file, b"empty").unwrap();
        assert!(empty.is_empty());
        assert_eq!(empty.name_bytes(), b"empty metadata");
        assert_eq!(empty.unique_id(), 56);
        assert!(empty.entries().next().is_none());
        assert!(empty.find_unique_named(b"missing").unwrap().is_none());
        let info = load(&file, b"events").unwrap();
        check_list(&info);
        let another = load(&file, b"events").unwrap();
        assert!(
            !info
                .entry(0)
                .unwrap()
                .same_target(another.entry(0).unwrap())
        );
    }
}

struct CountReads<'a> {
    source: MemorySource<&'a [u8]>,
    reads: Rc<Cell<usize>>,
}

impl ByteSource for CountReads<'_> {
    fn len(&self) -> u64 {
        self.source.len()
    }

    fn read_exact_at(&self, offset: u64, output: &mut [u8]) -> std::io::Result<()> {
        self.reads.set(self.reads.get() + 1);
        self.source.read_exact_at(offset, output)
    }
}

#[test]
fn snapshots_and_targets_keep_their_owner_charge_without_further_source_reads() {
    let reads = Rc::new(Cell::new(0));
    let file = RootFile::from_source(
        CountReads {
            source: MemorySource::new(EVENTS),
            reads: reads.clone(),
        },
        ReadOptions::with_budget(2_000_000).unwrap(),
    )
    .unwrap();
    let budget = file.memory_budget();
    let info = load(&file, b"events").unwrap();
    let text = available(&info, 1).clone();
    let count = reads.get();
    drop(file);
    check_list(&info);
    assert_eq!(reads.get(), count);
    let with_info = budget.snapshot().retained_bytes;
    drop(info);
    let with_text = budget.snapshot().retained_bytes;
    assert!(with_text < with_info);
    let record = text.record();
    let field = record.field_named(b"fString").unwrap().unwrap();
    assert_eq!(record.bytes(&field).unwrap(), b"A\0\x80\xffZ");
    assert_eq!(reads.get(), count);
    drop(text);
    assert!(budget.snapshot().retained_bytes < with_text);
}

#[test]
fn explicit_load_retries_budget_pressure_and_keeps_unregistered_links_visible() {
    let file = open(EVENTS);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let budget = file.memory_budget();
    let before = budget.snapshot();
    budget.set_limit(before.retained_bytes).unwrap();
    let error = tree.load_user_info().err().unwrap();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(budget.snapshot().retained_bytes, before.retained_bytes);
    budget.set_limit(before.limit_bytes).unwrap();
    let info = tree.load_user_info().unwrap().unwrap();
    check_list(&info);
    drop(info);
    assert_eq!(budget.snapshot().retained_bytes, before.retained_bytes);
    let mut registry = DecoderRegistry::empty();
    registry.set_metadata_policy(froot::MetadataPolicy::Automatic);
    let no_codecs = tree
        .load_user_info_with_registry(&registry)
        .unwrap()
        .unwrap();
    let first = no_codecs.entry(0).unwrap();
    let ObjectAvailability::Unavailable(named) = first.object() else {
        panic!("unregistered TNamed was interpreted implicitly");
    };
    assert_eq!(named.class_name(), b"TNamed");
    assert_eq!(named.class_version(), Some(1));
    assert!(first.same_target(no_codecs.entry(2).unwrap()));
}

#[test]
fn malformed_list_links_fail_as_a_unit_while_tree_entries_remain_readable() {
    let mut null_link = EVENTS.to_vec();
    let option = b"\x05alias";
    let at = null_link
        .windows(option.len())
        .position(|bytes| bytes == option)
        .unwrap();
    null_link[at - 4..at].fill(0);

    let mut bad_option = EVENTS.to_vec();
    let marker = b"\xff\0\0\x01\x04Loooo";
    let at = bad_option
        .windows(marker.len())
        .position(|bytes| bytes == marker)
        .unwrap();
    bad_option[at + 1..at + 5].copy_from_slice(&i32::MAX.to_be_bytes());

    let mut bad_object = EVENTS.to_vec();
    let marker = b"\x05A\0\x80\xffZ";
    let at = bad_object
        .windows(marker.len())
        .position(|bytes| bytes == marker)
        .unwrap();
    bad_object[at] = 6;

    for (bytes, kind, link) in [
        (null_link, ErrorKind::Unsupported, 2),
        (bad_option, ErrorKind::Malformed, 3),
        (bad_object, ErrorKind::Malformed, 1),
    ] {
        let file = open(&bytes);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let tree = file.open_tree(&key).unwrap();
        let before = file.accounting().retained_bytes;
        let error = tree.load_user_info().err().unwrap();
        assert_eq!(error.kind, kind);
        assert_eq!(error.element_index(), Some(link));
        assert_eq!(error.read_context.unwrap().dataset_key_offset, key.offset());
        assert_eq!(file.accounting().retained_bytes, before);
        let plan = tree.prepare(&tree.schema().field_at(0).unwrap()).unwrap();
        let batch = plan
            .reader(0..2, 2, 16)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap();
        assert_eq!(
            batch.column(plan.field()).unwrap().as_i32().unwrap(),
            &[12, 25]
        );
    }
}

#[test]
fn a_link_into_a_skipped_object_fails_without_publishing_the_list() {
    let mut fixtures = vec![EVENTS];
    if cfg!(feature = "zlib") {
        fixtures.push(include_bytes!("fixtures/ttree_user_info/events-zlib.root"));
    }
    for bytes in fixtures {
        let file = open(bytes);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"nested").unwrap().unwrap();
        let tree = file.open_tree(&key).unwrap();
        let before = file.accounting().retained_bytes;
        let error = tree.load_user_info().err().unwrap();
        assert_eq!(error.kind, ErrorKind::Unsupported);
        assert_eq!(
            error.context,
            "UserInfo reference enters an unavailable object"
        );
        assert_eq!(error.element_index(), Some(1));
        if key.object_bytes() > key.record_bytes() - u32::from(key.key_bytes()) {
            assert_eq!(error.offset, key.offset());
            assert_eq!(error.requested_bytes, u64::from(key.record_bytes()));
        }
        assert_eq!(error.read_context.unwrap().dataset_key_offset, key.offset());
        assert_eq!(file.accounting().retained_bytes, before);
        assert_eq!(tree.entries(), 2);
    }
}
