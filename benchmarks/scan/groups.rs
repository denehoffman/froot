//! Compare one lazy loop with a staged scan on the same grouped tree.
use super::{BUDGET, Checksum, Source, Stats, report};
use froot::{
    CountedValues, Error, MultiFileWriter, PrimitiveSlice as P, PrimitiveType as T, ReadOptions,
    RootFile, TreeBranchTarget as Target, TreeBranchValues as Values, TreeObject, WriteCompression,
    WriteOptions, io::MemorySource,
};
use std::{cell::Cell, io::Cursor};

const BASKET: usize = 256;
const REPEATS: usize = 4097;

fn fixture(compression: WriteCompression) -> (Vec<u8>, Checksum) {
    let input = include_bytes!("../../tests/fixtures/clones_dense/dense.root");
    let file = RootFile::from_source(
        MemorySource::new(&input[..]),
        ReadOptions::with_budget(BUDGET).unwrap(),
    )
    .unwrap();
    let tree = file.tree("events").unwrap();
    let batch = tree
        .select(["p4s"])
        .unwrap()
        .batches()
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let records = batch.branch_column("p4s").unwrap().as_record().unwrap();
    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(BUDGET, BASKET)
            .unwrap()
            .with_compression(compression),
    )
    .map_err(|e| e.error)
    .unwrap();
    let target = writer
        .add_tree_from_branches(
            &writer.root(),
            b"events",
            &[
                ("n", Target::Scalar(T::I32)),
                (
                    "score",
                    Target::Counted {
                        counter: 0,
                        primitive: T::I32,
                        inner_dimensions: &[],
                    },
                ),
                ("p4s", Target::Object(TreeObject::ClonesArray)),
            ],
        )
        .unwrap();
    let offsets = [0, 0, 3, 4, 9, 9, 11, 15, 16, 16];
    let mut expected = Checksum::default();
    for block in 0..REPEATS {
        let scores: [i32; 16] = std::array::from_fn(|slot| ((block * 16 + slot) % 13) as i32);
        for (event, range) in offsets.windows(2).enumerate() {
            for (i, &score) in scores[range[0]..range[1]].iter().enumerate() {
                if score == 0 {
                    expected.add((event * 400 + i * 4 + 41) as i32);
                }
            }
        }
        writer
            .append_branch_columns(
                &target,
                &[
                    P::I32(&[0, 3, 1, 5, 0, 2, 4, 1, 0]).into(),
                    Values::Counted(CountedValues {
                        offsets: &offsets,
                        inner_dimensions: &[],
                        values: P::I32(&scores),
                    }),
                    Values::Object(records),
                ],
            )
            .unwrap();
    }
    (
        writer
            .finish()
            .map_err(|e| e.error)
            .unwrap()
            .destination
            .into_inner(),
        expected,
    )
}

fn scan(data: &[u8], lazy: bool) -> Result<(Checksum, Stats), Error> {
    let source = Source {
        data: MemorySource::new(data),
        reads: Cell::new(0),
        bytes: Cell::new(0),
    };
    let file = RootFile::from_source(&source, ReadOptions::with_budget(BUDGET)?)?;
    let tree = file.tree("events")?;
    let mut sum = Checksum::default();
    source.reads.set(0);
    source.bytes.set(0);
    if lazy {
        let items = tree.group("n")?.at_index("p4s")?;
        for item in items.lazy_rows()? {
            let item = item?;
            if item.get::<i32>("score")? == 0 {
                sum.add((item.get::<f64>(["p4s", "fE"])? * 4.) as i32);
            }
        }
    } else {
        // At most five candidates per event. The score selects at most one.
        let mut entries = Vec::new();
        let mut slots = Vec::new();
        for batch in tree.select(["score"])?.batches()? {
            let batch = batch?;
            let scores = batch.branch_column("score")?.as_primitive_sequence()?;
            for (i, entry) in batch.entry_range().enumerate() {
                let P::I32(row) = scores.row(i)?.values() else {
                    unreachable!()
                };
                if let Some(slot) = row.iter().position(|&s| s == 0) {
                    entries.push(entry);
                    slots.push(slot);
                }
            }
        }
        let mut slots = slots.into_iter();
        for batch in tree.select(["p4s"])?.batches_for(&entries)? {
            let batch = batch?;
            let records = batch.branch_column("p4s")?.as_record()?;
            let arrays = records
                .column(&records.field_named(b"elements")?.unwrap())?
                .as_sequence()?;
            let elements = arrays.elements();
            let energy = elements
                .column(&elements.field_named(b"fE")?.unwrap())?
                .as_f64()?;
            for &offset in &arrays.offsets()[..batch.len()] {
                sum.add((energy[offset + slots.next().unwrap()] * 4.) as i32);
            }
        }
        assert!(slots.next().is_none());
    }
    Ok((
        sum,
        Stats {
            reads: source.reads.get(),
            bytes: source.bytes.get(),
            peak: file.accounting().peak_bytes,
        },
    ))
}

pub(super) fn run(samples: usize) {
    for (codec, compression) in [
        ("raw", WriteCompression::Raw),
        #[cfg(feature = "zlib")]
        ("zlib", WriteCompression::Zlib { level: 4 }),
    ] {
        let (data, expected) = fixture(compression);
        for (name, lazy) in [("GroupLazy", true), ("GroupStaged", false)] {
            report(
                &format!("TTree,{codec},{BASKET},3,{name}"),
                samples,
                &expected,
                || scan(&data, lazy),
            );
        }
    }
}
