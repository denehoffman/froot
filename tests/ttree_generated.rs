use froot::io::{ByteSource, MemorySource};
use froot::{
    CountedBranch, CountedTreeWriter, CountedValues, Error, EventBatch, EventMapping, FieldHandle,
    FixedLeaf, LeafValues, MultiFileWriter, PrimitiveSlice, PrimitiveType, ReadOptions, RootFile,
    TTree, TreeWriteTarget, WriteCompression, WriteOptions,
};
use std::io::Cursor;

#[path = "fixtures/ttree_generated/mutations.rs"]
mod mutations;

const BUDGET: u64 = 2_000_000;
const SEEDS: [u64; 8] = [0, 1, 9, 23, 44, 256, 0xc0de, 0x51c_e065];

// SplitMix64 with a fixed stream. All lengths below are bounded independently
// of the selected seed and of any sizes read back from a file.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }
}

struct Row {
    id: i32,
    bins: [i32; 2],
    text: Vec<u8>,
    pairs: Vec<f32>,
}

fn generate(seed: u64) -> Vec<Row> {
    let mut random = Random(seed);
    let entries = if seed == 0 {
        0
    } else {
        11 + (random.next() % 24) as usize
    };
    (0..entries)
        .map(|entry| {
            let id = match entry {
                0 => i32::MIN,
                1 => i32::MAX,
                _ => random.next() as i32,
            };
            let bins = [random.next() as i32, random.next() as i32];
            let text = (0..random.next() % 11)
                .map(|_| (1 + random.next() % 255) as u8)
                .collect();
            let pairs = (0..2 * (entry as u64 % 3 + random.next() % 4))
                .map(|coordinate| {
                    if coordinate == 0 {
                        -0.0
                    } else {
                        ((random.next() % 1024) as i32 - 512) as f32 * 0.25
                    }
                })
                .collect();
            Row {
                id,
                bins,
                text,
                pairs,
            }
        })
        .collect()
}

fn options(seed: u64, compression: WriteCompression) -> WriteOptions {
    WriteOptions::new(BUDGET, 2 + (seed % 7) as usize)
        .unwrap()
        .with_compression(compression)
}

fn write_profiles(rows: &[Row], seed: u64, compression: WriteCompression) -> (Vec<u8>, Vec<u8>) {
    let mut file =
        MultiFileWriter::new(Cursor::new(Vec::new()), options(seed, compression)).unwrap();
    let root = file.root();
    let ids = file
        .add_scalar_tree(&root, b"ids", b"id", PrimitiveType::I32)
        .unwrap();
    let leaves = [
        FixedLeaf {
            name: b"bin",
            primitive: PrimitiveType::I32,
            dimensions: &[2],
        },
        FixedLeaf {
            name: b"stamp",
            primitive: PrimitiveType::I32,
            dimensions: &[],
        },
    ];
    let bins = file
        .add_tree(
            &root,
            b"bins",
            b"packet",
            TreeWriteTarget::LeafList(&leaves),
        )
        .unwrap();
    let text = file
        .add_tree(
            &root,
            b"labels",
            b"text",
            TreeWriteTarget::CString { maximum: 16 },
        )
        .unwrap();

    let branches = [CountedBranch {
        name: b"pairs",
        primitive: PrimitiveType::F32,
        inner_dimensions: &[2],
        basket_entries: 4 + (seed % 6) as usize,
    }];
    let mut counted = CountedTreeWriter::new(
        Cursor::new(Vec::new()),
        b"events",
        b"n",
        &branches,
        options(seed, compression),
    )
    .unwrap();
    let chunk_size = 1 + ((seed >> 2) % 9) as usize;
    for (chunk_index, chunk) in rows.chunks(chunk_size).enumerate() {
        let id_values: Vec<_> = chunk.iter().map(|row| row.id).collect();
        let bin_values: Vec<_> = chunk.iter().flat_map(|row| row.bins).collect();
        let text_values: Vec<_> = chunk.iter().map(|row| row.text.as_slice()).collect();
        file.append_scalars(&ids, PrimitiveSlice::I32(&id_values))
            .unwrap();
        file.append_leaflist(
            &bins,
            &[
                LeafValues::FixedArray {
                    dimensions: &[2],
                    values: PrimitiveSlice::I32(&bin_values),
                },
                LeafValues::Scalar(PrimitiveSlice::I32(&id_values)),
            ],
        )
        .unwrap();
        file.append_strings(&text, &text_values).unwrap();

        let counts: Vec<_> = chunk
            .iter()
            .map(|row| (row.pairs.len() / 2) as i32)
            .collect();
        let offsets: Vec<_> = std::iter::once(0)
            .chain(counts.iter().scan(0, |offset, &count| {
                *offset += count as usize;
                Some(*offset)
            }))
            .collect();
        let pairs: Vec<_> = chunk
            .iter()
            .flat_map(|row| row.pairs.iter().copied())
            .collect();
        counted
            .append(
                &counts,
                &[CountedValues {
                    offsets: &offsets,
                    inner_dimensions: &[2],
                    values: PrimitiveSlice::F32(&pairs),
                }],
            )
            .unwrap();
        if chunk_index % 2 == 1 {
            file.flush().unwrap();
            counted.flush().unwrap();
        }
    }
    let finished = file.finish().unwrap();
    for dataset in [&ids, &bins, &text] {
        assert_eq!(finished.entries(dataset).unwrap(), rows.len() as u64);
    }
    let sequences = counted.finish().unwrap();
    assert_eq!(sequences.entries, rows.len() as u64);
    (
        finished.destination.into_inner(),
        sequences.destination.into_inner(),
    )
}

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(BUDGET).unwrap(),
    )
    .unwrap()
}

fn tree<'a, S: ByteSource>(file: &'a RootFile<S>, name: &[u8]) -> TTree<'a, S> {
    let keys = file.key_catalog();
    file.open_tree(&keys.key_latest(name).unwrap().unwrap())
        .unwrap()
}

fn field<S: ByteSource>(tree: &TTree<'_, S>, name: &[u8]) -> FieldHandle {
    tree.schema().field_named(name).unwrap().unwrap()
}

struct Ids;

impl EventMapping for Ids {
    type Binding = FieldHandle;
    type Columns<'batch> = &'batch [i32];
    type View<'batch> = i32;

    fn bind(field: &FieldHandle) -> Result<FieldHandle, Error> {
        Ok(field.clone())
    }

    fn bind_batch<'batch>(
        field: &FieldHandle,
        batch: &'batch EventBatch,
    ) -> Result<&'batch [i32], Error> {
        batch.column(field)?.as_i32()
    }

    fn view<'batch>(columns: &Self::Columns<'batch>, row: usize) -> Self::View<'batch> {
        columns[row]
    }
}

fn check_written(rows: &[Row], profiles: &[u8], sequences: &[u8], seed: u64) {
    let profiles = open(profiles);
    let ids = tree(&profiles, b"ids");
    let bins = tree(&profiles, b"bins");
    let labels = tree(&profiles, b"labels");
    let sequences = open(sequences);
    let events = tree(&sequences, b"events");
    let range = 0..rows.len() as u64;
    let count = field(&events, b"n");
    let pairs = field(&events, b"pairs");
    for (index, cap) in [1, 3 + (seed % 9) as usize, 19].into_iter().enumerate() {
        let cap_bytes = 512;
        let plan = ids.prepare(&field(&ids, b"id")).unwrap();
        let mapping = plan.prepare_mapping::<Ids>().unwrap();
        let mut cursor = 0;
        for batch in plan
            .reader(range.clone(), cap, cap_bytes)
            .unwrap()
            .batches()
        {
            let batch = batch.unwrap();
            assert!(!batch.is_empty());
            let view = batch.view_as(&mapping).unwrap();
            let dynamic = batch.column(plan.field()).unwrap().as_i32().unwrap();
            for (typed, &dynamic) in view.rows().zip(dynamic) {
                assert_eq!(typed, rows[cursor].id);
                assert_eq!(typed, dynamic);
                cursor += 1;
            }
        }
        assert_eq!(cursor, rows.len());

        let order = if index % 2 == 0 {
            [&count, &pairs]
        } else {
            [&pairs, &count]
        };
        let plan = events
            .prepare_projection(&order.map(FieldHandle::clone))
            .unwrap();
        let projected_pairs = plan.schema().field_named(b"pairs").unwrap().unwrap();
        let projected_count = plan.schema().field_named(b"n").unwrap().unwrap();
        let mut cursor = 0;
        for batch in plan
            .reader(range.clone(), cap, cap_bytes)
            .unwrap()
            .batches()
        {
            let batch = batch.unwrap();
            assert!(!batch.is_empty());
            let counts = batch.column(&projected_count).unwrap().as_i32().unwrap();
            for (index, &count) in counts.iter().enumerate() {
                let row = batch.row(index).unwrap();
                assert_eq!(row.entry(), cursor as u64);
                let pairs = row.primitive_sequence(&projected_pairs).unwrap();
                assert_eq!(pairs.inner_dimensions(), &[2]);
                assert_eq!(pairs.len() * 2, rows[cursor].pairs.len());
                assert_eq!(count as usize, pairs.len());
                let PrimitiveSlice::F32(values) = pairs.values() else {
                    panic!("expected f32 pairs")
                };
                assert!(
                    values
                        .iter()
                        .map(|v| v.to_bits())
                        .eq(rows[cursor].pairs.iter().map(|v| v.to_bits()))
                );
                cursor += 1;
            }
        }
        assert_eq!(cursor, rows.len());

        let plan = bins.prepare(&field(&bins, b"packet")).unwrap();
        let mut cursor = 0;
        for batch in plan
            .reader(range.clone(), cap, cap_bytes)
            .unwrap()
            .batches()
        {
            let batch = batch.unwrap();
            assert!(!batch.is_empty());
            for index in 0..batch.len() {
                let row = batch.row(index).unwrap();
                let record = row.record(plan.field()).unwrap();
                let bin = record.field_named(b"bin").unwrap().unwrap();
                let stamp = record.field_named(b"stamp").unwrap().unwrap();
                let array = record.fixed_array(&bin).unwrap();
                assert_eq!(array.values(), PrimitiveSlice::I32(&rows[cursor].bins));
                assert_eq!(record.i32(&stamp).unwrap(), rows[cursor].id);
                cursor += 1;
            }
        }
        assert_eq!(cursor, rows.len());

        let plan = labels.prepare(&field(&labels, b"text")).unwrap();
        let mut cursor = 0;
        for batch in plan
            .reader(range.clone(), cap, cap_bytes)
            .unwrap()
            .batches()
        {
            let batch = batch.unwrap();
            assert!(!batch.is_empty());
            for index in 0..batch.len() {
                assert_eq!(
                    batch.row(index).unwrap().bytes(plan.field()).unwrap(),
                    rows[cursor].text
                );
                cursor += 1;
            }
        }
        assert_eq!(cursor, rows.len());
    }
}

fn export_case(seed: u64, profile: &str, rows: &[Row], files: (&[u8], &[u8])) {
    use std::fmt::Write;
    let Some(dir) = std::env::var_os("FROOT_GENERATED_OUTPUT") else {
        return;
    };
    if ![0, 23, 0xc0de].contains(&seed) {
        return;
    }
    let prefix = std::path::Path::new(&dir).join(format!("{seed:016x}-{profile}"));
    std::fs::write(prefix.with_extension("root"), files.0).unwrap();
    std::fs::write(prefix.with_extension("counted.root"), files.1).unwrap();
    let mut expected = format!("{}\n", rows.len());
    for row in rows {
        write!(expected, "{} {} {} ", row.id, row.bins[0], row.bins[1]).unwrap();
        if row.text.is_empty() {
            expected.push('-');
        }
        for byte in &row.text {
            write!(expected, "{byte:02x}").unwrap();
        }
        write!(expected, " {}", row.pairs.len() / 2).unwrap();
        for value in &row.pairs {
            write!(expected, " {:08x}", value.to_bits()).unwrap();
        }
        expected.push('\n');
    }
    std::fs::write(prefix.with_extension("txt"), expected).unwrap();
}

#[test]
fn seeded_writer_inputs_agree_through_typed_views_and_varied_projections() {
    for seed in SEEDS {
        let rows = generate(seed);
        for (profile, compression) in [
            ("raw", WriteCompression::Raw),
            ("zlib", WriteCompression::Zlib { level: 4 }),
        ] {
            if profile == "zlib" && !cfg!(feature = "zlib") {
                continue;
            }
            eprintln!(
                "seed={seed:#018x} transport={profile} entries={}",
                rows.len()
            );
            let (profiles, sequences) = write_profiles(&rows, seed, compression);
            check_written(&rows, &profiles, &sequences, seed);
            export_case(seed, profile, &rows, (&profiles, &sequences));
        }
    }
}
