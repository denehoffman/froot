use froot::{
    ChoiceColumns, ChoiceValue, Error, ErrorKind, EventBatch, EventMapping, FieldHandle,
    FieldValues, PrimitiveSlice, PrimitiveType, RNTupleFieldTarget, RNTupleInput,
    RNTupleVariantTag, RNTupleWriteField, RNTupleWriteOptions, RNTupleWriter, ReadOptions,
    RootFile, Shape, io::MemorySource,
};
use std::{io::Cursor, ops::Range};
use xxhash_rust::xxh3::xxh3_64;

const PRODUCER: &[u8] = include_bytes!("fixtures/rntuple_choices/producer.root");

fn maybe(i: u64) -> Option<i32> {
    (!i.is_multiple_of(3) && !(5..10).contains(&i)).then_some(i as i32 * 5 - 43)
}

fn integer(i: u64) -> i32 {
    i as i32 * 9 - 100
}

fn real_bits(i: u64) -> u64 {
    if i == 1 {
        1 << 63
    } else {
        0x7ff8_0000_0000_0040 + i
    }
}

fn valueless(i: u64) -> bool {
    matches!(i, 2 | 7 | 11)
}

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(128_000).unwrap(),
    )
    .unwrap()
}

#[test]
fn reads_optional_and_variant_cases_from_root() {
    read_choices(PRODUCER, false, false);
    read_choices(PRODUCER, false, true);
}

fn read_choices(bytes: &[u8], written: bool, projected: bool) {
    let file = open(bytes);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let optional = ntuple.schema().field_named(b"maybe").unwrap().unwrap();
    let variant = ntuple.schema().field_named(b"choice").unwrap().unwrap();
    assert_eq!(optional.shape(), Some(Shape::Optional));
    assert_eq!(
        optional.element_shape(),
        Some(Shape::Primitive(PrimitiveType::I32))
    );
    assert_eq!(variant.shape(), Some(Shape::Variant));
    let plan = if projected {
        ntuple.prepare_members(&optional, &[&[b"_0"]]).unwrap()
    } else {
        ntuple.prepare(&optional).unwrap()
    };
    let optional = plan.field().clone();
    assert_eq!(plan.physical_columns().count(), 2);
    assert_eq!(
        plan.physical_column().bits_on_storage,
        if written { 64 } else { 32 }
    );
    let mut reader = plan.reader(0..15, 3, 8192).unwrap();
    for batch in reader.batches() {
        let batch = batch.unwrap();
        let columns = batch.column(&optional).unwrap().as_optional().unwrap();
        assert_eq!(columns.len(), batch.len());
        assert_eq!(
            batch.column(&variant).err().unwrap().kind,
            ErrorKind::InvalidHandle
        );
        for (local, entry) in batch.entry_range().enumerate() {
            match (columns.row(local).unwrap(), maybe(entry)) {
                (ChoiceValue::Absent, None) => (),
                (
                    ChoiceValue::Present {
                        alternative: 0,
                        index,
                        column,
                    },
                    Some(expected),
                ) => {
                    assert_eq!(column.as_i32().unwrap()[index], expected);
                }
                _ => panic!("optional state differs at entry {entry}"),
            }
        }
    }
    let plan = if projected {
        assert_eq!(
            ntuple
                .prepare_members(&variant, &[&[b"_0"]])
                .err()
                .unwrap()
                .kind,
            ErrorKind::InvalidRequest
        );
        ntuple
            .prepare_members(&variant, &[&[b"_0"], &[b"_1"]])
            .unwrap()
    } else {
        ntuple.prepare(&variant).unwrap()
    };
    let variant = plan.field().clone();
    assert_eq!(plan.physical_columns().count(), 3);
    assert_eq!(plan.physical_column().bits_on_storage, 96);
    let binding = plan.prepare_mapping::<ActiveVariant>().unwrap();
    let mut reader = plan.reader(1..15, 4, 8192).unwrap();
    let mut expected_entry = 1;
    for batch in reader.batches() {
        let batch = batch.unwrap();
        let mapping = batch.view_as(&binding);
        if written && batch.entry_range().any(valueless) {
            assert_eq!(mapping.err().unwrap().kind, ErrorKind::InvalidRequest);
        } else {
            assert_eq!(mapping.unwrap().len(), batch.len());
        }
        for (local, entry) in batch.entry_range().enumerate() {
            assert_eq!(entry, expected_entry);
            expected_entry += 1;
            let value = batch.row(local).unwrap().choice(&variant).unwrap();
            match value {
                ChoiceValue::Valueless if written && valueless(entry) => (),
                ChoiceValue::Present {
                    alternative: 0,
                    index,
                    column,
                } if !(written && valueless(entry)) && entry % 2 == 0 => {
                    assert_eq!(column.as_i32().unwrap()[index], integer(entry));
                }
                ChoiceValue::Present {
                    alternative: 1,
                    index,
                    column,
                } if !(written && valueless(entry)) && entry % 2 == 1 => {
                    assert_eq!(column.as_f64().unwrap()[index].to_bits(), real_bits(entry));
                }
                _ => panic!("variant state differs at entry {entry}"),
            }
        }
    }
    assert_eq!(expected_entry, 15);
}

struct ActiveVariant;

impl EventMapping for ActiveVariant {
    type Binding = FieldHandle;
    type Columns<'a> = ChoiceColumns<'a>;
    type View<'a> = ChoiceValue<'a>;

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        Ok(field.clone())
    }

    fn bind_batch<'a>(
        field: &Self::Binding,
        batch: &'a EventBatch,
    ) -> Result<Self::Columns<'a>, Error> {
        let cases = batch.column(field)?.as_variant()?;
        for row in 0..cases.len() {
            if matches!(cases.row(row)?, ChoiceValue::Valueless) {
                return Err(Error::codec(
                    ErrorKind::InvalidRequest,
                    "mapping requires an active alternative",
                ));
            }
        }
        Ok(cases)
    }

    fn view<'a>(columns: &Self::Columns<'a>, row: usize) -> Self::View<'a> {
        columns.row(row).expect("validated mapped case")
    }
}

fn scalar(values: PrimitiveSlice<'_>) -> RNTupleInput<'_> {
    RNTupleInput::Native(FieldValues::Scalar(values))
}

fn append(writer: &mut RNTupleWriter<Cursor<Vec<u8>>>, range: Range<u64>, malformed: bool) {
    let mut offsets = vec![0];
    let mut optional = Vec::new();
    let mut switches = Vec::new();
    let mut integers = Vec::new();
    let mut reals = Vec::new();
    for i in range {
        optional.extend(maybe(i));
        offsets.push(optional.len());
        if valueless(i) {
            switches.push(RNTupleVariantTag::Valueless);
        } else if i % 2 == 0 {
            switches.push(RNTupleVariantTag::Present {
                alternative: 0,
                index: integers.len(),
            });
            integers.push(integer(i));
        } else {
            switches.push(RNTupleVariantTag::Present {
                alternative: 1,
                index: reals.len(),
            });
            reals.push(f64::from_bits(real_bits(i)));
        }
    }
    if malformed {
        switches[0] = RNTupleVariantTag::Present {
            alternative: 1,
            index: 1000,
        };
    }
    let before = writer.entries();
    let outcome = writer.append_columns(&[
        RNTupleInput::Optional {
            offsets: &offsets,
            values: &scalar(PrimitiveSlice::I32(&optional)),
        },
        RNTupleInput::Variant {
            switches: &switches,
            alternatives: &[
                scalar(PrimitiveSlice::I32(&integers)),
                scalar(PrimitiveSlice::F64(&reals)),
            ],
        },
    ]);
    if malformed {
        assert_eq!(outcome.unwrap_err().kind, ErrorKind::InvalidRequest);
        assert_eq!(writer.entries(), before);
    } else {
        outcome.unwrap();
    }
}

#[test]
fn writes_native_choices_with_explicit_valueless_switches() {
    let i32 = RNTupleWriteField::Native(RNTupleFieldTarget {
        name: b"_0",
        primitive: PrimitiveType::I32,
        dimensions: &[],
    });
    let f64 = RNTupleWriteField::Native(RNTupleFieldTarget {
        name: b"_1",
        primitive: PrimitiveType::F64,
        dimensions: &[],
    });
    let opts = RNTupleWriteOptions::new(128_000, 2, 5).unwrap();
    let mut writer = RNTupleWriter::new_fields(
        Cursor::new(Vec::new()),
        b"events",
        &[
            RNTupleWriteField::Optional {
                name: b"maybe",
                value: &i32,
            },
            RNTupleWriteField::Variant {
                name: b"choice",
                alternatives: &[i32, f64],
            },
        ],
        opts,
    )
    .unwrap();
    assert_eq!(writer.physical_columns().count(), 5);
    append(&mut writer, 0..4, false);
    append(&mut writer, 4..9, true);
    append(&mut writer, 4..9, false);
    append(&mut writer, 9..15, false);
    let output = writer.finish().unwrap().destination.into_inner();
    read_choices(&output, true, false);
    read_choices(&output, true, true);
    if let Some(path) = std::env::var_os("FROOT_RNTUPLE_CHOICE_OUTPUT") {
        std::fs::write(path, output).unwrap();
    }
}

fn patch_first_page(
    source: &[u8],
    lane: usize,
    seal: bool,
    edit: impl FnOnce(&mut [u8]),
) -> Vec<u8> {
    let file = open(source);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let extent = ntuple.cluster_groups()[0].page_list;
    assert_eq!(extent.stored_bytes, extent.decoded_bytes);
    let start = extent.offset as usize;
    let bytes = &source[start..start + extent.stored_bytes as usize];
    let frame_len =
        |at| i64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()).unsigned_abs() as usize;
    let mut at = 16 + frame_len(16) + 2 * 12;
    for _ in 0..lane {
        at += frame_len(at);
    }
    let page = at + 12;
    assert!(i32::from_le_bytes(bytes[page..page + 4].try_into().unwrap()) < 0);
    let size = u32::from_le_bytes(bytes[page + 4..page + 8].try_into().unwrap()) as usize;
    let offset = u64::from_le_bytes(bytes[page + 8..page + 16].try_into().unwrap()) as usize;
    let mut file = source.to_vec();
    edit(&mut file[offset..offset + size]);
    if seal {
        let hash = xxh3_64(&file[offset..offset + size]);
        file[offset + size..offset + size + 8].copy_from_slice(&hash.to_le_bytes());
    }
    file
}

fn assert_malformed(bytes: &[u8], field: &[u8], context: &'static str) {
    let file = open(bytes);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(field).unwrap().unwrap();
    let plan = ntuple.prepare(&field).unwrap();
    let mut reader = plan.reader(0..1, 1, 8192).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!((error.kind, error.context), (ErrorKind::Malformed, context));
    assert_eq!(reader.next_entry(), 0);
}

#[test]
fn valid_checksums_do_not_hide_malformed_choice_coordinates() {
    let bad_tag = patch_first_page(PRODUCER, 2, true, |page| {
        assert_eq!(&page[8..12], &1u32.to_le_bytes());
        page[8..12].copy_from_slice(&3u32.to_le_bytes());
    });
    assert_malformed(
        &bad_tag,
        b"choice",
        "RNTuple variant tag exceeds declared alternatives",
    );
    let bad_index = patch_first_page(PRODUCER, 2, true, |page| {
        assert_eq!(&page[..8], &0u64.to_le_bytes());
        page[..8].copy_from_slice(&1u64.to_le_bytes());
    });
    assert_malformed(
        &bad_index,
        b"choice",
        "RNTuple variant index differs from its case coordinate",
    );
    let bad_optional = patch_first_page(PRODUCER, 0, true, |page| {
        assert_eq!(&page[..4], &0u32.to_le_bytes());
        page[..4].copy_from_slice(&2u32.to_le_bytes());
    });
    assert_malformed(
        &bad_optional,
        b"maybe",
        "RNTuple optional contains more than one element",
    );
}

#[test]
fn valueless_row_does_not_fetch_an_inactive_nested_alternative() {
    let i32 = RNTupleWriteField::Native(RNTupleFieldTarget {
        name: b"_0",
        primitive: PrimitiveType::I32,
        dimensions: &[],
    });
    let nested = RNTupleWriteField::Variant {
        name: b"_1",
        alternatives: &[i32],
    };
    let outer = RNTupleWriteField::Variant {
        name: b"value",
        alternatives: &[i32, nested],
    };
    let mut writer = RNTupleWriter::new_fields(
        Cursor::new(Vec::new()),
        b"events",
        &[outer],
        RNTupleWriteOptions::new(64_000, 2, 2).unwrap(),
    )
    .unwrap();
    let inner = RNTupleInput::Variant {
        switches: &[RNTupleVariantTag::Present {
            alternative: 0,
            index: 0,
        }],
        alternatives: &[scalar(PrimitiveSlice::I32(&[27]))],
    };
    writer
        .append_columns(&[RNTupleInput::Variant {
            switches: &[
                RNTupleVariantTag::Valueless,
                RNTupleVariantTag::Present {
                    alternative: 1,
                    index: 0,
                },
            ],
            alternatives: &[scalar(PrimitiveSlice::I32(&[])), inner],
        }])
        .unwrap();
    let bytes = writer.finish().unwrap().destination.into_inner();
    let changed = patch_first_page(&bytes, 2, false, |page| page[0] ^= 1);
    let file = open(&changed);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"value").unwrap().unwrap();
    let plan = ntuple.prepare(&field).unwrap();
    let mut reader = plan.reader(0..2, 1, 8192).unwrap();
    let without_payload = reader.try_next_batch().unwrap().unwrap();
    assert!(matches!(
        without_payload.row(0).unwrap().choice(&field).unwrap(),
        ChoiceValue::Valueless
    ));
    assert_eq!(
        reader.try_next_batch().err().unwrap().context,
        "RNTuple sealed page checksum mismatch"
    );
    assert_eq!(reader.next_entry(), 1);
}

#[test]
fn choice_batch_pressure_retries_without_advancing() {
    let file = open(PRODUCER);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let variant = ntuple.schema().field_named(b"choice").unwrap().unwrap();
    let plan = ntuple.prepare(&variant).unwrap();
    let mut reader = plan.reader(3..5, 1, 8192).unwrap();
    let before = reader.try_next_batch().unwrap().unwrap();
    let budget = file.memory_budget();
    let snapshot = budget.snapshot();
    budget.set_limit(snapshot.retained_bytes).unwrap();
    assert_eq!(
        reader.try_next_batch().err().unwrap().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(reader.next_entry(), 4);
    assert_eq!(budget.snapshot().retained_bytes, snapshot.retained_bytes);
    budget.set_limit(snapshot.limit_bytes).unwrap();
    assert_eq!(
        reader.try_next_batch().unwrap().unwrap().entry_range(),
        4..5
    );
    assert_eq!(before.entry_range(), 3..4);
}
