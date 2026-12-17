use froot::{
    ChoiceValue, Error, EventBatch, EventMapping, FieldHandle, PrimitiveSlice, ReadOptions,
    RootFile, ScalarValue, io::MemorySource,
};

const PRODUCER: &[u8] = include_bytes!("fixtures/rntuple_deferred/producer.root");

#[test]
fn reads_footer_additions_across_both_boundaries() {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let ntuple = file.open_rntuple(&key).unwrap();
    assert_eq!(ntuple.entries(), 14);
    assert_eq!(ntuple.physical_columns().len(), 15);
    assert_eq!(ntuple.alias_columns().len(), 2);
    for name in [
        "entry", "scalar", "flag", "pair", "label", "hits", "maybe", "choice", "last", "copy",
    ] {
        assert!(ntuple.fields().any(|field| field.name == name));
        let field = ntuple
            .schema()
            .field_named(name.as_bytes())
            .unwrap()
            .unwrap();
        let plan = ntuple.prepare(&field).unwrap();
        let typed =
            (name == "scalar" || name == "copy").then(|| plan.prepare_mapping::<Scalar>().unwrap());
        for (entries, cap) in [(0..14, 5), (1..7, 2), (8..12, 4), (10..14, 3)] {
            let mut reader = plan.reader(entries.clone(), cap, 8192).unwrap();
            let mut entries = entries;
            for batch in reader.batches() {
                let batch = batch.unwrap();
                let mapped = typed
                    .as_ref()
                    .map(|mapping| batch.view_as(mapping).unwrap());
                for (local, entry) in batch.entry_range().enumerate() {
                    assert_eq!(Some(entry), entries.next());
                    let row = batch.row(local).unwrap();
                    let i = entry as i32;
                    let pair = [i, -i];
                    match name {
                        "entry" => assert_eq!(row.scalar(&field).unwrap(), ScalarValue::I32(i)),
                        "scalar" | "copy" => {
                            let expected = if i < 4 { 0 } else { -10 * i };
                            assert_eq!(row.scalar(&field).unwrap(), ScalarValue::I32(expected));
                            assert_eq!(mapped.as_ref().unwrap().row(local).unwrap(), expected);
                        }
                        "flag" => assert_eq!(
                            row.scalar(&field).unwrap(),
                            ScalarValue::Bool(i >= 4 && i % 2 != 0)
                        ),
                        "pair" => assert_eq!(
                            row.fixed_array(&field).unwrap().values(),
                            PrimitiveSlice::I32(if i < 4 { &[0, 0] } else { &pair })
                        ),
                        "label" => {
                            let expected = if i < 6 {
                                String::new()
                            } else {
                                format!("label-{i}")
                            };
                            assert_eq!(row.bytes(&field).unwrap(), expected.as_bytes());
                        }
                        "hits" => {
                            let column = batch
                                .column(&field)
                                .unwrap()
                                .as_primitive_sequence()
                                .unwrap();
                            let expected = [-i, i + 10];
                            let expected = if i >= 6 && i % 2 == 0 {
                                &expected[..]
                            } else {
                                &[]
                            };
                            assert_eq!(
                                column.row(local).unwrap().values(),
                                PrimitiveSlice::I32(expected)
                            );
                        }
                        "maybe" => match row.choice(&field).unwrap() {
                            ChoiceValue::Absent if i < 6 || i % 2 == 0 => (),
                            ChoiceValue::Present {
                                alternative: 0,
                                index,
                                column,
                            } if i >= 6 && i % 2 != 0 => {
                                assert_eq!(column.as_i32().unwrap()[index], -3 * i);
                            }
                            _ => panic!("wrong optional at entry {entry}"),
                        },
                        "choice" => match row.choice(&field).unwrap() {
                            ChoiceValue::Valueless if i < 4 => (),
                            ChoiceValue::Present {
                                alternative: 0,
                                index,
                                column,
                            } if i >= 4 && i % 2 == 0 => {
                                assert_eq!(column.as_i32().unwrap()[index], 10 * i);
                            }
                            ChoiceValue::Present {
                                alternative: 1,
                                index,
                                column,
                            } if i >= 4 && i % 2 != 0 => {
                                assert_eq!(column.as_f64().unwrap()[index], f64::from(i) + 0.25);
                            }
                            _ => panic!("wrong variant at entry {entry}"),
                        },
                        "last" => assert_eq!(
                            row.scalar(&field).unwrap(),
                            ScalarValue::F64(if i < 9 { 0. } else { f64::from(i) + 0.5 })
                        ),
                        _ => unreachable!(),
                    }
                }
            }
            assert!(entries.is_empty());
        }
    }
}

struct Scalar;

impl EventMapping for Scalar {
    type Binding = FieldHandle;
    type Columns<'a> = &'a [i32];
    type View<'a> = i32;

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        Ok(field.clone())
    }

    fn bind_batch<'a>(
        field: &Self::Binding,
        batch: &'a EventBatch,
    ) -> Result<Self::Columns<'a>, Error> {
        batch.column(field)?.as_i32()
    }

    fn view<'a>(columns: &Self::Columns<'a>, row: usize) -> Self::View<'a> {
        columns[row]
    }
}

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(128_000).unwrap(),
    )
    .unwrap()
}

fn patch_footer(edit: impl FnOnce(&mut [u8])) -> Vec<u8> {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let ntuple = file.open_rntuple(&key).unwrap();
    let extent = ntuple.footer();
    assert_eq!(extent.stored_bytes, extent.decoded_bytes);
    let mut bytes = PRODUCER.to_vec();
    let footer = &mut bytes[extent.offset as usize..(extent.offset + extent.stored_bytes) as usize];
    edit(footer);
    seal(footer);
    bytes
}

fn seal(envelope: &mut [u8]) {
    let at = envelope.len() - 8;
    let checksum = xxhash_rust::xxh3::xxh3_64(&envelope[..at]);
    envelope[at..].copy_from_slice(&checksum.to_le_bytes());
}

fn frame_end(bytes: &[u8], at: usize) -> usize {
    at + i64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()).unsigned_abs() as usize
}

fn set_scalar_first(footer: &mut [u8], first: u64) {
    let fields = 24 + 8; // Skip the extension record preamble.
    let first_column = frame_end(footer, fields) + 12;
    let offset = first_column + 20;
    assert_eq!(&footer[offset..offset + 8], &4u64.to_le_bytes());
    footer[offset..offset + 8].copy_from_slice(&first.to_le_bytes());
}

#[test]
fn rejects_the_nested_deferred_critical_feature() {
    let bytes = patch_footer(|footer| footer[8] |= 1);
    let file = open(&bytes);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let error = file.open_rntuple(&key).err().unwrap();
    assert_eq!(error.kind, froot::ErrorKind::Unsupported);
    assert_eq!(
        error.context,
        "RNTuple nested deferred columns are unsupported"
    );
}

#[test]
fn rejects_stored_pages_before_the_deferred_boundary_without_publishing_a_batch() {
    let bytes = patch_footer(|footer| set_scalar_first(footer, 5));
    let file = open(&bytes);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let ntuple = file.open_rntuple(&key).unwrap();
    let field = ntuple.schema().field_named(b"scalar").unwrap().unwrap();
    let plan = ntuple.prepare(&field).unwrap();
    let mut reader = plan.reader(3..6, 3, 1024).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, froot::ErrorKind::Malformed);
    assert_eq!(error.read_context.unwrap().entries, Some(3..6));
    assert_eq!(reader.next_entry(), 3);
}

#[test]
fn combines_synthetic_and_stored_elements_in_one_cluster() {
    let mut bytes = patch_footer(|footer| set_scalar_first(footer, 5));
    let page_list = {
        let file = open(&bytes);
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        let ntuple = file.open_rntuple(&key).unwrap();
        ntuple.cluster_groups()[1].page_list
    };
    assert_eq!(page_list.stored_bytes, page_list.decoded_bytes);
    let page_offset = {
        let start = page_list.offset as usize;
        let list = &mut bytes[start..start + page_list.stored_bytes as usize];
        let locations = frame_end(list, 16) + 12;
        let scalar = frame_end(list, locations + 12) + 12;
        assert_eq!(&list[scalar..scalar + 4], &(-2i32).to_le_bytes());
        assert_eq!(&list[scalar + 4..scalar + 8], &8u32.to_le_bytes());
        let offset = u64::from_le_bytes(list[scalar + 8..scalar + 16].try_into().unwrap());
        list[scalar..scalar + 4].copy_from_slice(&(-1i32).to_le_bytes());
        list[scalar + 4..scalar + 8].copy_from_slice(&4u32.to_le_bytes());
        list[scalar + 8..scalar + 16].copy_from_slice(&(offset + 4).to_le_bytes());
        list[scalar + 16..scalar + 24].copy_from_slice(&5i64.to_le_bytes());
        seal(list);
        offset as usize + 4
    };
    seal(&mut bytes[page_offset..page_offset + 12]);

    let file = open(&bytes);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let ntuple = file.open_rntuple(&key).unwrap();
    let field = ntuple.schema().field_named(b"copy").unwrap().unwrap();
    let plan = ntuple.prepare(&field).unwrap();
    let mut reader = plan.reader(3..8, 5, 1024).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(
        batch.column(&field).unwrap().as_i32().unwrap(),
        &[0, 0, -50, -60, -70]
    );
}

#[test]
fn reads_implicit_values_without_reading_any_page_payload() {
    use froot::io::ByteSource;
    use std::{cell::Cell, io, ops::Range};

    struct ReadWindow {
        allowed: Cell<Option<Range<u64>>>,
    }
    impl ByteSource for ReadWindow {
        fn len(&self) -> u64 {
            PRODUCER.len() as u64
        }

        fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
            let guard = self.allowed.take();
            if let Some(range) = &guard {
                assert!(offset >= range.start && offset + dst.len() as u64 <= range.end);
            }
            self.allowed.set(guard);
            MemorySource::new(PRODUCER).read_exact_at(offset, dst)
        }
    }

    let source = ReadWindow {
        allowed: Cell::new(None),
    };
    let file = RootFile::from_source(&source, ReadOptions::with_budget(128_000).unwrap()).unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let ntuple = file.open_rntuple(&key).unwrap();
    let extent = ntuple.cluster_groups()[0].page_list;
    source
        .allowed
        .set(Some(extent.offset..extent.offset + extent.stored_bytes));
    for name in [
        b"copy".as_slice(),
        b"label",
        b"hits",
        b"maybe",
        b"choice",
        b"last",
    ] {
        let field = ntuple.schema().field_named(name).unwrap().unwrap();
        let plan = ntuple.prepare(&field).unwrap();
        let mut reader = plan.reader(1..4, 2, 8192).unwrap();
        let batches = reader.batches().collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(batches.iter().map(EventBatch::len).sum::<usize>(), 3);
    }
}
