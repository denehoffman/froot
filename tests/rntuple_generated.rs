use froot::{
    ChoiceValue, ErrorKind, EventBatch, FieldValues, MultiFileWriter, PrimitiveSlice,
    PrimitiveType, RNTuple, RNTupleFieldTarget, RNTupleInput, RNTuplePreparedRead,
    RNTupleStreamedClass, RNTupleVariantTag, RNTupleWriteField, RNTupleWriteTarget, ReadOptions,
    RecordView, RootFile, WriteCompression, WriteOptions,
    io::{ByteSource, MemorySource},
};
use std::{fmt::Write as _, io::Cursor, ops::Range, path::Path};

#[path = "fixtures/rntuple_generated/mutations.rs"]
mod mutations;
#[path = "fixtures/seeded.rs"]
mod seeded;
use seeded::{I32Mapping, Random};

const SEEDS: [u64; 8] = [0, 1, 9, 23, 44, 256, 0xc0de, 0x51c_e065];
const WRITE_BUDGET: u64 = 2_000_000;
const READ_BUDGET: u64 = 512 * 1024;
const STREAM_SOURCE: &[u8] = include_bytes!("fixtures/rntuple_streamed/producer.root");

#[derive(Clone, Copy, Debug)]
enum Choice {
    Valueless,
    Int(i32),
    Real(u64),
}

struct Row {
    id: i32,
    samples: Vec<[i32; 2]>,
    choice: Choice,
    position: u64,
}

struct Attribute {
    range: Range<u64>,
    code: i32,
}

struct Case {
    rows: Vec<Row>,
    attributes: Vec<Attribute>,
}

#[test]
fn generated_native_streamed_and_linked_values_agree_across_batch_partitions() {
    for seed in SEEDS {
        let case = generate(seed);
        for (profile, compression) in [
            ("raw", WriteCompression::Raw),
            ("zlib", WriteCompression::Zlib { level: 4 }),
        ] {
            if profile == "zlib" && !cfg!(feature = "zlib") {
                continue;
            }
            eprintln!("seed={seed:#018x} profile={profile}");
            let bytes = write_case(&case, seed, compression);
            check_case(&case, &bytes, seed);
            export_case(&case, &bytes, seed, profile);
        }
    }
}

fn generate(seed: u64) -> Case {
    let mut random = Random(seed);
    let entries = if seed == 0 {
        0
    } else {
        12 + random.next() % 17
    };
    let rows = (0..entries)
        .map(|entry| {
            let id = match entry {
                0 => i32::MIN,
                1 => i32::MAX,
                _ => random.next() as i32,
            };
            let samples = (0..random.next() % 6)
                .map(|_| [random.next() as i32, random.next() as i32])
                .collect();
            let choice = match entry % 6 {
                0 => Choice::Valueless,
                1 => Choice::Real((-0.0f64).to_bits()),
                2 => Choice::Real(0x7ff8_0000_0000_0000 | (random.next() & 0xffff)),
                _ => Choice::Int(random.next() as i32),
            };
            Row {
                id,
                samples,
                choice,
                position: random.next() % 13,
            }
        })
        .collect::<Vec<_>>();
    let attributes = (0..entries)
        .step_by(3)
        .map(|row| {
            let start = random.next() % (entries + 1);
            let length = if row == 0 {
                0
            } else {
                random.next() % (entries - start + 1)
            };
            Attribute {
                range: start..start + length,
                code: rows[row as usize].id,
            }
        })
        .collect();
    Case { rows, attributes }
}

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(READ_BUDGET).unwrap(),
    )
    .unwrap()
}

fn dataset<'a, S: ByteSource>(file: &'a RootFile<S>, name: &[u8]) -> RNTuple<'a, S> {
    let keys = file.key_catalog();
    file.open_rntuple(&keys.key_latest(name).unwrap().unwrap())
        .unwrap()
}

fn scalar(values: PrimitiveSlice<'_>) -> RNTupleInput<'_> {
    RNTupleInput::Native(FieldValues::Scalar(values))
}

fn field<'a>(
    name: &'a [u8],
    primitive: PrimitiveType,
    dimensions: &'a [usize],
) -> RNTupleWriteField<'a> {
    RNTupleWriteField::Native(RNTupleFieldTarget {
        name,
        primitive,
        dimensions,
    })
}

fn write_case(case: &Case, seed: u64, compression: WriteCompression) -> Vec<u8> {
    let page = 1 + seed as usize % 4;
    let cluster = page + 2 + seed as usize % 5;
    let options = WriteOptions::new(WRITE_BUDGET, 2)
        .unwrap()
        .with_compression(compression);
    let mut writer = MultiFileWriter::new(Cursor::new(Vec::new()), options).unwrap();
    let root = writer.root();
    let native = writer
        .add_rntuple(
            &root,
            b"events",
            RNTupleWriteTarget {
                fields: &[
                    field(b"id", PrimitiveType::I32, &[]),
                    RNTupleWriteField::Sequence {
                        name: b"samples",
                        element: &field(b"_0", PrimitiveType::I32, &[2]),
                    },
                    RNTupleWriteField::Variant {
                        name: b"choice",
                        alternatives: &[
                            field(b"_0", PrimitiveType::I32, &[]),
                            field(b"_1", PrimitiveType::F64, &[]),
                        ],
                    },
                ],
                page_entries: page,
                cluster_entries: cluster,
                registry: None,
            },
        )
        .unwrap();
    let streamed = writer
        .add_rntuple(
            &root,
            b"streamed",
            RNTupleWriteTarget {
                fields: &[RNTupleWriteField::Streamed {
                    name: b"position",
                    class: RNTupleStreamedClass::TVector3,
                }],
                // Streamed pages hold several class bodies so the zlib
                // profile exercises compressed storage as well as raw fallback.
                page_entries: page + 8,
                cluster_entries: cluster + 8,
                registry: None,
            },
        )
        .unwrap();
    writer
        .create_rntuple_attribute_set(
            &native,
            b"quality",
            &[field(b"code", PrimitiveType::I32, &[])],
        )
        .unwrap();
    writer
        .create_rntuple_attribute_set(&native, b"empty", &[])
        .unwrap();

    let producer = open(STREAM_SOURCE);
    let source = dataset(&producer, b"events");
    let source_position = source.schema().field_named(b"v3").unwrap().unwrap();
    let source_plan = source.prepare(&source_position).unwrap();
    for (index, chunk) in case.rows.chunks(1 + (seed as usize >> 3) % 8).enumerate() {
        let ids = chunk.iter().map(|row| row.id).collect::<Vec<_>>();
        let samples = chunk
            .iter()
            .flat_map(|row| row.samples.iter().flatten().copied())
            .collect::<Vec<_>>();
        let sample_offsets = std::iter::once(0)
            .chain(chunk.iter().scan(0, |end, row| {
                *end += row.samples.len();
                Some(*end)
            }))
            .collect::<Vec<_>>();
        let mut ints = Vec::new();
        let mut reals = Vec::new();
        let switches = chunk
            .iter()
            .map(|row| match row.choice {
                Choice::Valueless => RNTupleVariantTag::Valueless,
                Choice::Int(value) => {
                    let index = ints.len();
                    ints.push(value);
                    RNTupleVariantTag::Present {
                        alternative: 0,
                        index,
                    }
                }
                Choice::Real(bits) => {
                    let index = reals.len();
                    reals.push(f64::from_bits(bits));
                    RNTupleVariantTag::Present {
                        alternative: 1,
                        index,
                    }
                }
            })
            .collect::<Vec<_>>();
        writer
            .append_rntuple(
                &native,
                &[
                    scalar(PrimitiveSlice::I32(&ids)),
                    RNTupleInput::Sequence {
                        offsets: &sample_offsets,
                        elements: &RNTupleInput::Native(FieldValues::FixedArray {
                            dimensions: &[2],
                            values: PrimitiveSlice::I32(&samples),
                        }),
                    },
                    RNTupleInput::Variant {
                        switches: &switches,
                        alternatives: &[
                            scalar(PrimitiveSlice::I32(&ints)),
                            scalar(PrimitiveSlice::F64(&reals)),
                        ],
                    },
                ],
            )
            .unwrap();
        for row in chunk {
            let batch = source_plan
                .reader(row.position..row.position + 1, 1, 4096)
                .unwrap()
                .try_next_batch()
                .unwrap()
                .unwrap();
            let record = batch.column(&source_position).unwrap().as_record().unwrap();
            writer
                .append_rntuple(&streamed, &[RNTupleInput::Streamed(record)])
                .unwrap();
        }
        if index % 3 == 1 {
            writer.flush().unwrap();
        }
    }
    for attribute in &case.attributes {
        writer
            .append_rntuple_attribute(
                &native,
                b"quality",
                attribute.range.start,
                attribute.range.end - attribute.range.start,
                &[scalar(PrimitiveSlice::I32(&[attribute.code]))],
            )
            .unwrap();
    }
    let memory = writer.memory_budget();
    memory.set_limit(memory.snapshot().retained_bytes).unwrap();
    let finished = writer.finish().unwrap();
    assert_eq!(
        finished.rntuple_entries(&native).unwrap(),
        case.rows.len() as u64
    );
    assert_eq!(
        finished.rntuple_entries(&streamed).unwrap(),
        case.rows.len() as u64
    );
    assert!(memory.snapshot().peak_bytes <= WRITE_BUDGET);
    let bytes = finished.destination.into_inner();
    assert!(bytes.len() < 64 * 1024);
    bytes
}

fn check_rows<S: ByteSource>(
    plan: &RNTuplePreparedRead<'_, '_, S>,
    rows: &[Row],
    cap: usize,
    mut check_batch: impl FnMut(&EventBatch, &[Row]),
) {
    let mut next = 0;
    let mut reader = plan.reader(0..rows.len() as u64, cap, 2048).unwrap();
    for batch in reader.batches() {
        let batch = batch.unwrap();
        assert_eq!(batch.entry_range().start, next as u64);
        check_batch(&batch, &rows[next..next + batch.len()]);
        next += batch.len();
    }
    assert_eq!(next, rows.len());
}

fn check_case(case: &Case, bytes: &[u8], seed: u64) {
    let file = open(bytes);
    let events = dataset(&file, b"events");
    let streamed = dataset(&file, b"streamed");
    let id = events.schema().field_named(b"id").unwrap().unwrap();
    let samples = events.schema().field_named(b"samples").unwrap().unwrap();
    let choice = events.schema().field_named(b"choice").unwrap().unwrap();
    let position = streamed.schema().field_named(b"position").unwrap().unwrap();
    let ids = events.prepare(&id).unwrap();
    let typed = ids.prepare_mapping::<I32Mapping>().unwrap();
    let samples = events.prepare(&samples).unwrap();
    let positions = streamed.prepare(&position).unwrap();
    let quality = events.open_attribute_set("quality").unwrap().unwrap();
    assert_eq!(events.entries(), case.rows.len() as u64);
    assert_eq!(streamed.entries(), case.rows.len() as u64);
    assert_eq!(quality.entries(), case.attributes.len() as u64);
    assert_eq!(
        events
            .open_attribute_set("empty")
            .unwrap()
            .unwrap()
            .entries(),
        0
    );
    let keys = file.key_catalog();
    assert_eq!(keys.keys().count(), 2);
    assert!(keys.key_latest(b"quality").unwrap().is_none());
    assert!(keys.key_latest(b"empty").unwrap().is_none());
    let cap = 2 + seed as usize % 9;
    for cap in [1, cap, 19] {
        check_rows(&ids, &case.rows, cap, |batch, rows| {
            let mapped = batch.view_as(&typed).unwrap();
            let column = batch.column(&id).unwrap().as_i32().unwrap();
            assert_eq!(mapped.len(), rows.len());
            assert_eq!(column.len(), rows.len());
            assert!(
                mapped
                    .rows()
                    .zip(column)
                    .zip(rows)
                    .all(|((value, &dynamic), row)| value == row.id && dynamic == row.id)
            );
        });
        check_rows(&samples, &case.rows, cap, |batch, rows| {
            let column = batch
                .column(samples.field())
                .unwrap()
                .as_primitive_sequence()
                .unwrap();
            assert_eq!(column.inner_dimensions(), &[2]);
            for (index, row) in rows.iter().enumerate() {
                assert_eq!(
                    column.row(index).unwrap().values(),
                    PrimitiveSlice::I32(row.samples.as_flattened())
                );
            }
        });
        let choice = if cap == 1 {
            events.prepare(&choice).unwrap()
        } else {
            events
                .prepare_members(&choice, &[&[b"_1"], &[b"_0"]])
                .unwrap()
        };
        check_rows(&choice, &case.rows, cap, |batch, rows| {
            for (index, row) in rows.iter().enumerate() {
                let actual = batch.row(index).unwrap().choice(choice.field()).unwrap();
                check_choice(actual, row.choice);
            }
        });
        check_rows(&positions, &case.rows, cap, |batch, rows| {
            assert_eq!(batch.source_class().unwrap().name(), b"TVector3");
            for (index, row) in rows.iter().enumerate() {
                let record = batch.row(index).unwrap().record(&position).unwrap();
                check_position(record, row.position);
            }
        });
        let mut next = 0;
        for batch in quality
            .reader(0..case.attributes.len() as u64, cap, 2048)
            .unwrap()
            .batches()
        {
            let batch = batch.unwrap();
            let values = batch.records();
            let code = values.field_named(b"code").unwrap().unwrap();
            for local in 0..values.len() {
                let expected = &case.attributes[next];
                assert_eq!(batch.range(local).unwrap(), expected.range);
                assert_eq!(
                    values.row(local).unwrap().i32(&code).unwrap(),
                    expected.code
                );
                next += 1;
            }
        }
        assert_eq!(next, case.attributes.len());
    }
    if !case.rows.is_empty() {
        let mut reader = ids.reader(0..2, 1, 2048).unwrap();
        let first = reader.try_next_batch().unwrap().unwrap();
        let memory = file.memory_budget();
        let before = memory.snapshot();
        memory.set_limit(before.retained_bytes).unwrap();
        let error = reader.try_next_batch().err().unwrap();
        assert_eq!(error.kind, ErrorKind::ResourceLimit);
        assert_eq!(error.read_context.unwrap().entries, Some(1..2));
        assert_eq!(reader.next_entry(), 1);
        assert_eq!(memory.snapshot().retained_bytes, before.retained_bytes);
        memory.set_limit(before.limit_bytes).unwrap();
        let second = reader.try_next_batch().unwrap().unwrap();
        assert_eq!(
            second.column(&id).unwrap().as_i32().unwrap(),
            [case.rows[1].id]
        );
        drop((reader, ids, typed, positions, quality, samples, keys));
        drop((events, streamed));
        drop(file);
        assert_eq!(
            first.column(&id).unwrap().as_i32().unwrap(),
            [case.rows[0].id]
        );
        assert!(memory.snapshot().peak_bytes <= READ_BUDGET);
    }
}

fn check_choice(actual: ChoiceValue<'_>, expected: Choice) {
    match (actual, expected) {
        (ChoiceValue::Valueless, Choice::Valueless) => (),
        (
            ChoiceValue::Present {
                alternative: 0,
                index,
                column,
            },
            Choice::Int(value),
        ) => {
            assert_eq!(column.as_i32().unwrap()[index], value);
        }
        (
            ChoiceValue::Present {
                alternative: 1,
                index,
                column,
            },
            Choice::Real(bits),
        ) => {
            assert_eq!(column.as_f64().unwrap()[index].to_bits(), bits);
        }
        (_, expected) => panic!("wrong generated variant for {expected:?}"),
    }
}

fn check_position(record: RecordView<'_>, source: u64) {
    let entry = source as f64;
    for (name, expected) in [
        (b"fX", -entry - 0.5),
        (b"fY", entry + 0.25),
        (b"fZ", -3.0 * entry - 0.125),
    ] {
        let field = record.field_named(name).unwrap().unwrap();
        assert_eq!(record.f64(&field).unwrap(), expected);
    }
}

fn export_case(case: &Case, bytes: &[u8], seed: u64, profile: &str) {
    let Some(directory) = std::env::var_os("FROOT_RNTUPLE_GENERATED_OUTPUT") else {
        return;
    };
    if ![0, 23, 0xc0de].contains(&seed) {
        return;
    }
    let output = Path::new(&directory).join(format!("{seed:016x}-{profile}"));
    std::fs::write(output.with_extension("root"), bytes).unwrap();
    let mut expected = format!("{} {}\n", case.rows.len(), case.attributes.len());
    for row in &case.rows {
        let (tag, bits) = match row.choice {
            Choice::Valueless => (0, 0),
            Choice::Int(value) => (1, u64::from(value as u32)),
            Choice::Real(bits) => (2, bits),
        };
        write!(
            expected,
            "{} {tag} {bits} {} {}",
            row.id,
            row.position,
            row.samples.len()
        )
        .unwrap();
        for &[first, second] in &row.samples {
            write!(expected, " {first} {second}").unwrap();
        }
        expected.push('\n');
    }
    for attribute in &case.attributes {
        writeln!(
            expected,
            "{} {} {}",
            attribute.range.start, attribute.range.end, attribute.code
        )
        .unwrap();
    }
    std::fs::write(output.with_extension("txt"), expected).unwrap();
}
