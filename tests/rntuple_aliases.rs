use froot::{ErrorKind, PrimitiveSlice, ReadOptions, RootFile, io::MemorySource};
use std::ops::Range;
use xxhash_rust::xxh3::xxh3_64;

const PRODUCER: &[u8] = include_bytes!("fixtures/rntuple_aliases/producer.root");

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(160_000).unwrap(),
    )
    .unwrap()
}

fn event(row: u64) -> i32 {
    row as i32 * 77 - 600
}

#[test]
fn projected_scalar_keeps_its_identity_across_representation_switches() {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field_id = |name| ntuple.fields().find(|field| field.name == name).unwrap().id;
    assert_eq!(
        ntuple.projection_source(field_id("alias")),
        Some(field_id("event"))
    );
    assert_eq!(ntuple.projection_source(field_id("event")), None);
    assert_eq!(ntuple.physical_columns().len(), 13);
    assert_eq!(ntuple.alias_columns().len(), 12);
    let event_field = ntuple.schema().field_named(b"event").unwrap().unwrap();
    let alias = ntuple.schema().field_named(b"alias").unwrap().unwrap();
    let direct = ntuple.prepare(&event_field).unwrap();
    let projected = ntuple.prepare(&alias).unwrap();
    assert_eq!(
        direct.physical_columns().collect::<Vec<_>>(),
        projected.physical_columns().collect::<Vec<_>>()
    );
    for (field, plan) in [(event_field.clone(), direct), (alias.clone(), projected)] {
        let mut reader = plan.reader(1..17, 8, 128).unwrap();
        let mut next = 1;
        for batch in reader.batches() {
            let batch = batch.unwrap();
            assert_eq!(batch.field().name(), field.name());
            let other = if field.name() == b"alias" {
                &event_field
            } else {
                &alias
            };
            assert_eq!(
                batch.column(other).err().unwrap().kind,
                ErrorKind::InvalidHandle
            );
            for (local, row) in batch.entry_range().enumerate() {
                assert_eq!(row, next);
                assert_eq!(batch.row(local).unwrap().i32(&field).unwrap(), event(row));
                next += 1;
            }
        }
        assert_eq!(next, 17);
    }
}

#[test]
fn an_unsupported_active_encoding_fails_only_the_selected_read() {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let quality = ntuple.schema().field_named(b"quality").unwrap().unwrap();
    let plan = ntuple.prepare(&quality).unwrap();
    let columns = plan
        .physical_columns()
        .map(|column| column.type_code)
        .collect::<Vec<_>>();
    assert_eq!(columns, [0x0b, 0x0c]);
    let mut good = plan.reader(6..12, 6, 128).unwrap();
    let batch = good.try_next_batch().unwrap().unwrap();
    assert_eq!(
        batch.column(&quality).unwrap().as_f32().unwrap(),
        [3.0, 3.5, 4.0, 4.5, 5.0, 5.5]
    );

    let mut mixed = plan.reader(6..13, 7, 128).unwrap();
    let error = mixed.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(mixed.next_entry(), 6);
    let sibling = ntuple.schema().field_named(b"alias").unwrap().unwrap();
    let plan = ntuple.prepare(&sibling).unwrap();
    let mut reader = plan.reader(12..13, 1, 128).unwrap();
    let independent = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(
        independent.column(&sibling).unwrap().as_i32().unwrap(),
        [event(12)]
    );
}

fn frame(bytes: &[u8], at: usize) -> Range<usize> {
    let len = i64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()).unsigned_abs() as usize;
    at..at + len
}

fn end_of_text(bytes: &[u8], at: usize) -> usize {
    at + 4 + u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

fn seal(envelope: &mut [u8]) {
    let at = envelope.len() - 8;
    let checksum = xxh3_64(&envelope[..at]);
    envelope[at..].copy_from_slice(&checksum.to_le_bytes());
}

fn patch_header(edit: impl FnOnce(&mut [u8], Range<usize>, Range<usize>)) -> Vec<u8> {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let extent = ntuple.header();
    assert_eq!(extent.stored_bytes, extent.decoded_bytes);
    let mut corrupted = PRODUCER.to_vec();
    let envelope =
        &mut corrupted[extent.offset as usize..(extent.offset + extent.stored_bytes) as usize];
    let mut offset = 16;
    for _ in 0..3 {
        offset = end_of_text(envelope, offset);
    }
    let fields = frame(envelope, offset);
    let physical = frame(envelope, fields.end);
    let aliases = frame(envelope, physical.end);
    edit(envelope, fields, aliases);
    seal(envelope);
    corrupted
}

fn assert_bad_header(bytes: &[u8], context: &'static str) {
    let file = open(bytes);
    let keys = file.key_catalog();
    let error = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .err()
        .unwrap();
    assert_eq!((error.kind, error.context), (ErrorKind::Malformed, context));
}

#[test]
fn rejects_aliases_to_unrelated_columns_and_collection_paths() {
    let unrelated_column = patch_header(|header, _, aliases| {
        let alias = aliases.start + 12;
        assert_eq!(&header[alias + 8..alias + 12], &0u32.to_le_bytes());
        header[alias + 8..alias + 12].copy_from_slice(&4u32.to_le_bytes());
    });
    assert_bad_header(
        &unrelated_column,
        "RNTuple alias does not match its source column and position",
    );

    let wrong_path = patch_header(|header, fields, aliases| {
        // xs._0 (field 9) originally follows points._0._0 (field 3).
        // Keep the alias columns consistent with the new scalar source field 0.
        let mut at = fields.start + 12;
        for _ in 0..9 {
            at = frame(header, at).end;
        }
        let mut projection = at + 24;
        for _ in 0..4 {
            projection = end_of_text(header, projection);
        }
        assert_eq!(&header[projection..projection + 4], &3u32.to_le_bytes());
        header[projection..projection + 4].copy_from_slice(&0u32.to_le_bytes());
        let mut at = aliases.start + 12;
        while at < aliases.end {
            if header[at + 12..at + 16] == 9u32.to_le_bytes() {
                let physical = u32::from_le_bytes(header[at + 8..at + 12].try_into().unwrap());
                header[at + 8..at + 12].copy_from_slice(&(physical - 4).to_le_bytes());
            }
            at = frame(header, at).end;
        }
    });
    assert_bad_header(
        &wrong_path,
        "RNTuple projection does not share its source collection path",
    );
}

#[test]
fn rejects_partially_suppressed_string_representations_before_publication() {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let extent = ntuple.cluster_groups()[1].page_list;
    assert_eq!(extent.stored_bytes, extent.decoded_bytes);
    let mut corrupted = PRODUCER.to_vec();
    let list =
        &mut corrupted[extent.offset as usize..(extent.offset + extent.stored_bytes) as usize];
    let mut at = frame(list, 16).end + 2 * 12;
    for _ in 0..8 {
        at = frame(list, at).end;
    }
    let inactive_char = frame(list, at);
    let index = frame(list, inactive_char.end);
    let empty_char = frame(list, index.end);
    assert_eq!(inactive_char.len(), 20);
    assert_eq!(empty_char.len(), 24);
    let swapped = [
        &list[empty_char.clone()],
        &list[index],
        &list[inactive_char],
    ]
    .concat();
    list[at..empty_char.end].copy_from_slice(&swapped);
    seal(list);

    let file = open(&corrupted);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let copy = ntuple.schema().field_named(b"copy").unwrap().unwrap();
    let plan = ntuple.prepare(&copy).unwrap();
    let mut reader = plan.reader(5..8, 3, 4096).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(
        (error.kind, error.context),
        (
            ErrorKind::Malformed,
            "RNTuple representation has partially suppressed columns"
        )
    );
    assert_eq!(reader.next_entry(), 5);
}

#[test]
fn collection_and_string_projections_follow_their_sources() {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let points = ntuple.schema().field_named(b"points").unwrap().unwrap();
    let xs = ntuple.schema().field_named(b"xs").unwrap().unwrap();
    let points_plan = ntuple.prepare(&points).unwrap();
    let xs_plan = ntuple.prepare(&xs).unwrap();
    let points_columns = points_plan.physical_columns().collect::<Vec<_>>();
    let xs_columns = xs_plan.physical_columns().collect::<Vec<_>>();
    assert_eq!(xs_columns.len(), 4);
    assert_eq!(points_columns.len(), 5);
    assert!(
        xs_columns
            .iter()
            .all(|column| points_columns.contains(column))
    );
    let mut points_reader = points_plan.reader(0..18, 8, 8192).unwrap();
    for batch in points_reader.batches() {
        let batch = batch.unwrap();
        let values = batch.column(&points).unwrap().as_sequence().unwrap();
        let source = values.elements();
        let x = source.field_named(b"_0").unwrap().unwrap();
        let y = source.field_named(b"_1").unwrap().unwrap();
        for (local, row) in batch.entry_range().enumerate() {
            let view = values.row(local).unwrap();
            assert_eq!(view.len(), (row % 5) as usize);
            for i in 0..view.len() {
                let point = view.row(i).unwrap();
                assert_eq!(point.i32(&x).unwrap(), event(row) - i as i32 * 9);
                assert_eq!(point.f64(&y).unwrap(), (row * 2 + i as u64) as f64 / 4.0);
            }
        }
    }
    assert_eq!(points_reader.next_entry(), 18);
    let mut xs_reader = xs_plan.reader(0..18, 8, 8192).unwrap();
    for batch in xs_reader.batches() {
        let batch = batch.unwrap();
        for (local, row) in batch.entry_range().enumerate() {
            let view = batch.row(local).unwrap().primitive_sequence(&xs).unwrap();
            let PrimitiveSlice::I32(actual) = view.values() else {
                panic!("expected i32 sequence");
            };
            let expected: Vec<_> = (0..row % 5).map(|i| event(row) - i as i32 * 9).collect();
            assert_eq!(actual, expected);
        }
    }
    assert_eq!(xs_reader.next_entry(), 18);
    let selected = ntuple.prepare_members(&points, &[&[b"_0"]]).unwrap();
    assert!(selected.physical_columns().eq(xs_columns));
    let x = selected.field().children().unwrap().next().unwrap();
    let mut reader = selected.reader(1..17, 7, 8192).unwrap();
    for result in reader.batches() {
        let batch = result.unwrap();
        let values = batch
            .column(selected.field())
            .unwrap()
            .as_sequence()
            .unwrap();
        assert!(values.elements().field_named(b"_1").unwrap().is_none());
        for (local, row) in batch.entry_range().enumerate() {
            let view = values.row(local).unwrap();
            assert_eq!(view.len(), (row % 5) as usize);
            for slot in 0..view.len() {
                assert_eq!(
                    view.row(slot).unwrap().i32(&x).unwrap(),
                    event(row) - slot as i32 * 9
                );
            }
        }
    }
    assert_eq!(reader.next_entry(), 17);
    let length = ntuple.schema().field_named(b"length").unwrap().unwrap();
    let plan = ntuple.prepare(&length).unwrap();
    assert_eq!(plan.physical_columns().count(), 2);
    let mut reader = plan.reader(0..18, 5, 8192).unwrap();
    for batch in reader.batches() {
        let batch = batch.unwrap();
        for (local, row) in batch.entry_range().enumerate() {
            assert_eq!(batch.row(local).unwrap().u64(&length).unwrap(), row % 5);
        }
    }
    assert_eq!(reader.next_entry(), 18);
    let label = ntuple.schema().field_named(b"label").unwrap().unwrap();
    let copy = ntuple.schema().field_named(b"copy").unwrap().unwrap();
    let a = ntuple.prepare(&label).unwrap();
    let b = ntuple.prepare(&copy).unwrap();
    assert_eq!(
        a.physical_columns().collect::<Vec<_>>(),
        b.physical_columns().collect::<Vec<_>>()
    );
    for (field, plan) in [(label, a), (copy, b)] {
        let mut reader = plan.reader(1..17, 7, 420).unwrap();
        for batch in reader.batches() {
            let batch = batch.unwrap();
            for (local, row) in batch.entry_range().enumerate() {
                let expected: Vec<_> = if (6..12).contains(&row) {
                    Vec::new()
                } else {
                    (0..row % 5 * 11)
                        .map(|i| (row * 17 + i * 29) as u8)
                        .collect()
                };
                assert_eq!(batch.row(local).unwrap().bytes(&field).unwrap(), expected);
            }
        }
        assert_eq!(reader.next_entry(), 17);
    }
}
