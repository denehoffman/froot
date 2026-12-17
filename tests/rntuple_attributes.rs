use froot::{
    ChoiceValue, ErrorKind, PrimitiveSlice, RNTuple, RNTupleAttributeRelation, ReadOptions,
    RootFile, Shape, io::MemorySource,
};

const PRODUCER: &[u8] = include_bytes!("fixtures/rntuple_attributes/producer.root");

#[test]
fn range_queries_return_original_rows_and_unclipped_ranges() {
    use froot::RNTupleAttributeRelation::{ContainedBy, Contains, Intersects};

    let file = open(PRODUCER);
    let owner = owner(&file);
    let set = owner.open_attribute_set("calibration").unwrap().unwrap();
    for (entries, relation, expected) in [
        (3..4, Contains, &[(1, 3..6), (2, 0..6), (3, 3..6)][..]),
        (3..6, Contains, &[(1, 3..6), (2, 0..6), (3, 3..6)][..]),
        (3..6, ContainedBy, &[(1, 3..6), (3, 3..6)][..]),
        (
            2..7,
            Intersects,
            &[(1, 3..6), (2, 0..6), (3, 3..6), (4, 6..12)][..],
        ),
        (6..12, Intersects, &[(4, 6..12)][..]),
        (12..12, Contains, &[][..]),
        (12..12, ContainedBy, &[][..]),
        (12..12, Intersects, &[][..]),
    ] {
        let range = owner.entry_range(entries).unwrap();
        let mut query = set.query(&range, relation, 2, 4096).unwrap();
        let hits = query
            .matches()
            .map(|hit| {
                let hit = hit.unwrap();
                (hit.entry, hit.range)
            })
            .collect::<Vec<_>>();
        assert_eq!(hits, expected);
        assert!(query.try_next_match().unwrap().is_none());
    }
}

#[test]
fn range_queries_match_the_pinned_root_oracle() {
    use RNTupleAttributeRelation::{ContainedBy, Contains, Intersects};

    let file = open(PRODUCER);
    let owner = owner(&file);
    for line in include_str!("fixtures/rntuple_attributes/queries.tsv").lines() {
        let mut fields = line.split('\t');
        let set = owner
            .open_attribute_set(fields.next().unwrap())
            .unwrap()
            .unwrap();
        let relation = match fields.next().unwrap() {
            "cover" | "contains" => Contains,
            "inside" => ContainedBy,
            "overlap" => Intersects,
            other => panic!("unknown oracle relation {other}"),
        };
        let start = fields.next().unwrap().parse().unwrap();
        let end = fields.next().unwrap().parse().unwrap();
        let expected: Vec<u64> = fields.map(|id| id.parse().unwrap()).collect();
        let range = owner.entry_range(start..end).unwrap();
        let hits = set
            .query(&range, relation, 2, 4096)
            .unwrap()
            .matches()
            .map(|hit| hit.unwrap().entry)
            .collect::<Vec<_>>();
        assert_eq!(hits, expected, "{line}");
    }
}

#[test]
fn rejects_invalid_and_foreign_query_ranges() {
    use RNTupleAttributeRelation::Intersects;

    let file = open(PRODUCER);
    let other_file = open(PRODUCER);
    let other_owner = owner(&other_file);
    let owner = owner(&file);
    let set = owner.open_attribute_set("calibration").unwrap().unwrap();
    let keys = file.key_catalog();
    let control = file
        .open_rntuple(&keys.key_latest(b"control").unwrap().unwrap())
        .unwrap();
    assert_eq!(owner.entries(), control.entries());
    let foreign_owner = control.entry_range(0..12).unwrap();
    let foreign_empty = other_owner.entry_range(12..12).unwrap();
    for range in [&foreign_owner, &foreign_empty] {
        let error = set.query(range, Intersects, 3, 4096).err().unwrap();
        assert_eq!(error.kind, ErrorKind::InvalidHandle);
    }

    for (start, end) in [(9, 3), (0, 13), (13, 13), (0, u64::MAX)] {
        let error = owner.entry_range(start..end).err().unwrap();
        assert_eq!(error.kind, ErrorKind::InvalidRequest);
    }

    let reopened = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let range = reopened.entry_range(3..4).unwrap();
    let hit = set
        .query(&range, Intersects, 3, 4096)
        .unwrap()
        .try_next_match()
        .unwrap()
        .unwrap();
    let values = set
        .reader(hit.entry..hit.entry + 1, 1, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let records = values.records();
    let code = records.field_named(b"code").unwrap().unwrap();
    assert_eq!(records.column(&code).unwrap().as_i32().unwrap(), [11]);
    assert_eq!(values.range(0).unwrap(), hit.range);
}

#[test]
fn query_retries_memory_pressure_without_skipping_a_match() {
    let file = open(PRODUCER);
    let owner = owner(&file);
    let set = owner.open_attribute_set("calibration").unwrap().unwrap();
    let range = owner.entry_range(0..12).unwrap();
    let mut query = set
        .query(&range, RNTupleAttributeRelation::Intersects, 3, 4096)
        .unwrap();
    let budget = file.memory_budget();
    let before = budget.snapshot();
    budget.set_limit(before.retained_bytes).unwrap();
    let error = query.try_next_match().err().unwrap();
    assert_eq!(error.kind, ErrorKind::ResourceLimit);
    assert_eq!(error.read_context.unwrap().entries, Some(0..1));
    assert_eq!(budget.snapshot().retained_bytes, before.retained_bytes);
    budget.set_limit(before.limit_bytes).unwrap();
    let hits = query
        .matches()
        .map(|hit| hit.unwrap().entry)
        .collect::<Vec<_>>();
    assert_eq!(hits, [1, 2, 3, 4]);
}

#[test]
fn cancellation_discards_matches_buffered_by_the_query() {
    let cancel = froot::CancellationToken::new();
    let options = ReadOptions::with_budget(196_608)
        .unwrap()
        .with_cancellation(cancel.clone());
    let file = RootFile::from_source(MemorySource::new(PRODUCER), options).unwrap();
    let owner = owner(&file);
    let set = owner.open_attribute_set("calibration").unwrap().unwrap();
    let range = owner.entry_range(0..12).unwrap();
    let before = file.accounting().retained_bytes;
    let mut query = set
        .query(&range, RNTupleAttributeRelation::Intersects, 6, 4096)
        .unwrap();
    assert_eq!(query.try_next_match().unwrap().unwrap().entry, 1);
    cancel.cancel();
    let error = query.try_next_match().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Cancelled);
    assert_eq!(error.read_context.unwrap().entries, Some(2..3));
    assert!(query.try_next_match().unwrap().is_none());
    assert_eq!(file.accounting().retained_bytes, before);
}

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(196_608).unwrap(),
    )
    .unwrap()
}

fn owner<'a>(file: &'a RootFile<MemorySource<&[u8]>>) -> RNTuple<'a, MemorySource<&'a [u8]>> {
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    file.open_rntuple(&key).unwrap()
}

#[test]
fn discovers_linked_sets_and_reads_original_ranges_and_native_values() {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    assert_eq!(keys.keys().count(), 2);
    assert!(keys.key_latest(b"calibration").unwrap().is_none());
    let owner = file.open_rntuple(&key).unwrap();
    assert_eq!(owner.entries(), 12);
    assert_eq!(
        owner
            .attribute_sets()
            .map(|set| (set.name, set.schema_major, set.schema_minor))
            .collect::<Vec<_>>(),
        [
            ("monitor", 1, 0),
            ("calibration", 1, 0),
            ("café", 1, 0),
            ("range_only", 1, 0)
        ]
    );
    assert!(owner.open_attribute_set("absent").unwrap().is_none());

    let spare = owner.open_attribute_set("café").unwrap().unwrap();
    assert_eq!(spare.entries(), 0);
    assert_eq!(
        spare
            .fields()
            .map(|f| f.name().to_vec())
            .collect::<Vec<_>>(),
        [b"code"]
    );
    assert!(
        spare
            .reader(0..0, 3, 4096)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .is_none()
    );

    let monitor = owner.open_attribute_set("monitor").unwrap().unwrap();
    let mut reader = monitor.reader(0..2, 8, 4096).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(
        (batch.range(0).unwrap(), batch.range(1).unwrap()),
        (0..0, 0..12)
    );
    let records = batch.records();
    let field = records.field_named(b"code").unwrap().unwrap();
    assert_eq!(
        records.column(&field).unwrap().as_i32().unwrap(),
        [100, 101]
    );

    let calibration = owner.open_attribute_set("calibration").unwrap().unwrap();
    let labels = [
        "empty_zero",
        "inner",
        "wide",
        "same_start",
        "tail",
        "empty_eof",
    ];
    let ranges = [0..0, 3..6, 0..6, 3..6, 6..12, 12..12];
    let mut fields = calibration.fields();
    let code = fields.next().unwrap();
    let label = fields.next().unwrap();
    let hits = fields.next().unwrap();
    let quality = fields.next().unwrap();
    assert_eq!(
        (code.name(), label.name(), hits.name(), quality.name()),
        (
            b"code".as_slice(),
            b"label".as_slice(),
            b"hits".as_slice(),
            b"quality".as_slice()
        )
    );
    assert_eq!(quality.shape(), Some(Shape::Optional));
    assert!(fields.next().is_none());
    drop(owner);
    for (expected_entries, cap) in [(0..6, 2), (1..6, 5)] {
        let mut reader = calibration
            .reader(expected_entries.clone(), cap, 12_288)
            .unwrap();
        let mut expected_entries = expected_entries;
        for batch in reader.batches() {
            let batch = batch.unwrap();
            let records = batch.records();
            for (row, entry) in batch.entry_range().enumerate() {
                assert_eq!(Some(entry), expected_entries.next());
                let entry = entry as usize;
                assert_eq!(batch.range(row).unwrap(), ranges[entry]);
                let record = records.row(row).unwrap();
                assert_eq!(record.i32(&code).unwrap(), 10 + entry as i32);
                assert_eq!(record.bytes(&label).unwrap(), labels[entry].as_bytes());
                let sequence = records
                    .column(&hits)
                    .unwrap()
                    .as_primitive_sequence()
                    .unwrap();
                let stored = [entry as i32, -(entry as i32)];
                let expected = if entry.is_multiple_of(2) {
                    &[][..]
                } else {
                    &stored[..]
                };
                assert_eq!(
                    sequence.row(row).unwrap().values(),
                    PrimitiveSlice::I32(expected)
                );
                match record.choice(&quality).unwrap() {
                    ChoiceValue::Absent if entry.is_multiple_of(2) => (),
                    ChoiceValue::Present {
                        alternative: 0,
                        index,
                        column,
                    } if !entry.is_multiple_of(2) => {
                        assert_eq!(column.as_f64().unwrap()[index], entry as f64 + 0.5);
                    }
                    _ => panic!("wrong optional at row {entry}"),
                }
            }
        }
        assert!(expected_entries.is_empty());
    }
}

#[test]
fn reads_ranges_with_an_empty_user_schema() {
    let file = open(PRODUCER);
    let set = owner(&file)
        .open_attribute_set("range_only")
        .unwrap()
        .unwrap();
    assert_eq!(set.entries(), 1);
    assert_eq!(set.fields().count(), 0);
    let mut reader = set.reader(0..1, 1, 4096).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 0..1);
    assert_eq!(batch.range(0).unwrap(), 0..3);
    assert_eq!(batch.records().fields().count(), 0);
}

fn frame_end(bytes: &[u8], at: usize) -> usize {
    at + i64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()).unsigned_abs() as usize
}

fn size_at(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

fn offset_at(bytes: &[u8], at: usize) -> usize {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()) as usize
}

fn seal(envelope: &mut [u8]) {
    let at = envelope.len() - 8;
    let checksum = xxhash_rust::xxh3::xxh3_64(&envelope[..at]);
    envelope[at..].copy_from_slice(&checksum.to_le_bytes());
}

fn owner_footer() -> std::ops::Range<usize> {
    let extent = owner(&open(PRODUCER)).footer();
    assert_eq!(extent.stored_bytes, extent.decoded_bytes);
    extent.offset as usize..(extent.offset + extent.stored_bytes) as usize
}

fn first_link(footer: &[u8]) -> usize {
    frame_end(footer, frame_end(footer, 24)) + 12
}

fn patch_links(edit: impl FnOnce(&mut [u8], usize, usize)) -> Vec<u8> {
    let mut bytes = PRODUCER.to_vec();
    let footer = &mut bytes[owner_footer()];
    let first = first_link(footer);
    let second = frame_end(footer, first);
    edit(footer, first, second);
    seal(footer);
    bytes
}

#[test]
fn rejects_invalid_attribute_names_at_owner_discovery() {
    let duplicate = patch_links(|footer, first, second| {
        footer[second + 28..second + 32].copy_from_slice(&7u32.to_le_bytes());
        footer.copy_within(first + 32..first + 39, second + 32);
    });
    let reserved = patch_links(|footer, first, _| {
        footer[first + 32..first + 34].copy_from_slice(b"__");
    });
    let empty = patch_links(|footer, first, _| footer[first + 28..first + 32].fill(0));
    let invalid_utf8 = patch_links(|footer, first, _| footer[first + 32] = 0xff);
    for (bytes, context) in [
        (duplicate, "duplicate RNTuple attribute set name"),
        (reserved, "reserved RNTuple attribute set name"),
        (empty, "invalid RNTuple metadata name"),
        (invalid_utf8, "invalid UTF-8 in RNTuple metadata"),
    ] {
        let file = open(&bytes);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let error = file.open_rntuple(&key).err().unwrap();
        assert_eq!((error.kind, error.context), (ErrorKind::Malformed, context));
    }
}

#[test]
fn unknown_attribute_schema_versions_leave_other_sets_accessible() {
    for (major, minor) in [(2u16, 0u16), (1, 1)] {
        let bytes = patch_links(|footer, first, _| {
            footer[first + 8..first + 10].copy_from_slice(&major.to_le_bytes());
            footer[first + 10..first + 12].copy_from_slice(&minor.to_le_bytes());
        });
        let file = open(&bytes);
        let owner = owner(&file);
        let descriptor = owner.attribute_sets().next().unwrap();
        assert_eq!(
            (descriptor.schema_major, descriptor.schema_minor),
            (major, minor)
        );
        let error = owner.open_attribute_set("monitor").err().unwrap();
        assert_eq!(error.kind, ErrorKind::Unsupported);
        assert_eq!(
            error.context,
            "unsupported RNTuple attribute schema version"
        );
        assert_eq!(
            owner
                .open_attribute_set("calibration")
                .unwrap()
                .unwrap()
                .entries(),
            6
        );
    }
}

fn anchor_extent(bytes: &[u8], anchor: usize, member: usize) -> std::ops::Range<usize> {
    let be_word = |at| u64::from_be_bytes(bytes[at..at + 8].try_into().unwrap()) as usize;
    let offset = be_word(anchor + member);
    let stored = be_word(anchor + member + 8);
    assert_eq!(stored, be_word(anchor + member + 16));
    offset..offset + stored
}

fn linked_anchor(index: usize) -> usize {
    let footer = &PRODUCER[owner_footer()];
    let link = (0..index).fold(first_link(footer), |at, _| frame_end(footer, at));
    offset_at(footer, link + 20)
}

fn page_list(bytes: &[u8], footer: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let footer = &bytes[footer];
    let group = frame_end(footer, 24) + 12;
    let offset = offset_at(footer, group + 40);
    let size = size_at(footer, group + 36);
    assert_eq!(size, offset_at(footer, group + 28));
    offset..offset + size
}

#[test]
fn query_reads_range_columns_without_reading_user_values() {
    let footer = anchor_extent(PRODUCER, linked_anchor(1), 38);
    let locations = &PRODUCER[page_list(PRODUCER, footer)];
    let code = (0..2).fold(frame_end(locations, 16) + 24, |at, _| {
        frame_end(locations, at)
    });
    let page = offset_at(locations, code + 20);
    let mut bytes = PRODUCER.to_vec();
    bytes[page] ^= 1;
    let file = open(&bytes);
    let owner = owner(&file);
    let set = owner.open_attribute_set("calibration").unwrap().unwrap();
    let range = owner.entry_range(3..4).unwrap();
    let mut query = set
        .query(&range, RNTupleAttributeRelation::Intersects, 3, 4096)
        .unwrap();
    assert_eq!(
        query
            .matches()
            .map(|hit| hit.unwrap().entry)
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    let mut reader = set.reader(1..2, 3, 4096).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Malformed);
    assert_eq!(error.context, "RNTuple sealed page checksum mismatch");
}

#[test]
fn an_out_of_domain_range_never_publishes_a_partial_batch() {
    let footer = anchor_extent(PRODUCER, linked_anchor(1), 38);
    let locations = &PRODUCER[page_list(PRODUCER, footer)];
    let start_column = frame_end(locations, 16) + 24;
    let first_length_page = frame_end(locations, start_column) + 12;
    let page = offset_at(locations, first_length_page + 8);
    let size = size_at(locations, first_length_page + 4);
    assert_eq!(offset_at(PRODUCER, page + 8), 3);
    for bad_len in [10u64, u64::MAX] {
        let mut bytes = PRODUCER.to_vec();
        bytes[page + 8..page + 16].copy_from_slice(&bad_len.to_le_bytes());
        seal(&mut bytes[page..page + size + 8]);
        let file = open(&bytes);
        let owner = owner(&file);
        let set = owner.open_attribute_set("calibration").unwrap().unwrap();
        let mut reader = set.reader(0..2, 2, 4096).unwrap();
        let error = reader.try_next_batch().err().unwrap();
        assert_eq!(error.kind, ErrorKind::Malformed);
        assert_eq!(
            error.context,
            "RNTuple attribute range exceeds its owner entries"
        );
        assert_eq!(error.read_context.unwrap().entries, Some(0..2));
        assert_eq!(reader.next_entry(), 0);

        let range = owner.entry_range(6..7).unwrap();
        let mut query = set
            .query(&range, RNTupleAttributeRelation::Intersects, 2, 4096)
            .unwrap();
        let error = query.try_next_match().err().unwrap();
        assert_eq!(error.kind, ErrorKind::Malformed);
        assert_eq!(error.read_context.unwrap().entries, Some(0..2));
        assert!(query.try_next_match().unwrap().is_none());
    }
}

#[test]
fn rejects_nested_links() {
    let owner_footer = &PRODUCER[owner_footer()];
    let link = first_link(owner_footer);
    let record = &owner_footer[link..frame_end(owner_footer, link)];
    let mut bytes = PRODUCER.to_vec();
    let footer = &mut bytes[anchor_extent(PRODUCER, linked_anchor(0), 38)];
    let groups = frame_end(footer, 24);
    let links = frame_end(footer, groups);
    // Reuse space in the empty schema extension for a well-framed nested link.
    footer.copy_within(groups..links, 32);
    footer[24..32].copy_from_slice(&8i64.to_le_bytes());
    let links = frame_end(footer, 32);
    let list_size = footer.len() - 8 - links;
    footer[links..links + 8].copy_from_slice(&(-(list_size as i64)).to_le_bytes());
    footer[links + 8..links + 12].copy_from_slice(&1u32.to_le_bytes());
    let item = links + 12;
    footer[item..item + record.len()].copy_from_slice(record);
    footer[item..item + 8].copy_from_slice(&((list_size - 12) as i64).to_le_bytes());
    seal(footer);

    let file = open(&bytes);
    let error = owner(&file).open_attribute_set("monitor").err().unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(
        error.context,
        "nested RNTuple attribute sets are unsupported"
    );
}

#[test]
fn rejects_streamed_user_fields() {
    let anchor = linked_anchor(0);
    let header = anchor_extent(PRODUCER, anchor, 14);
    let footer = anchor_extent(PRODUCER, anchor, 38);
    let locations = page_list(PRODUCER, footer.clone());
    let mut bytes = PRODUCER.to_vec();
    let header = &mut bytes[header];
    let name_list = (0..3).fold(16, |at, _| at + 4 + size_at(header, at));
    let code_field = (0..3).fold(name_list + 12, |at, _| frame_end(header, at));
    assert_eq!(&header[code_field + 28..code_field + 32], b"code");
    header[code_field + 20..code_field + 22].copy_from_slice(&4u16.to_le_bytes());
    seal(header);
    let checksum: [u8; 8] = header[header.len() - 8..].try_into().unwrap();
    for (position, envelope) in [(16, footer), (8, locations)] {
        let envelope = &mut bytes[envelope];
        envelope[position..position + 8].copy_from_slice(&checksum);
        seal(envelope);
    }
    let file = open(&bytes);
    let error = owner(&file).open_attribute_set("monitor").err().unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(
        error.context,
        "RNTuple attribute sets cannot use ROOT-streamed fields"
    );
}
