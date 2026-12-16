//! Local TTree and RNTuple scan benchmark. See README.md for the timing boundary.
use froot::io::{ByteSource, MemorySource};
use froot::{
    FieldValues, MultiFileWriter, PrimitiveSlice, PrimitiveType, RNTupleFieldTarget,
    RNTupleWriteOptions, RNTupleWriter, ReadOptions, RootFile, ScalarBatch, ScanRow,
    WriteCompression, WriteOptions,
};
use std::cell::Cell;
use std::io::{self, Cursor};
use std::time::Instant;

const ENTRIES: i32 = 262_147;
const BUDGET: u64 = 64 << 20;

struct Source<'a> {
    data: MemorySource<&'a [u8]>,
    reads: Cell<usize>,
    bytes: Cell<usize>,
}

impl ByteSource for Source<'_> {
    fn len(&self) -> u64 {
        self.data.len()
    }

    fn read_exact_at(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
        self.reads.set(self.reads.get() + 1);
        self.bytes.set(self.bytes.get() + out.len());
        self.data.read_exact_at(offset, out)
    }
}

#[derive(Clone, Copy, Debug)]
enum Dataset {
    TTree,
    RNTuple,
}

fn fixture(
    dataset: Dataset,
    x: &[i32],
    y: &[i32],
    width: usize,
    unit: usize,
    compression: WriteCompression,
) -> Vec<u8> {
    let mut fields = vec![("x".to_owned(), PrimitiveType::I32)];
    fields.extend((2..width).map(|i| (format!("aux_{i}"), PrimitiveType::I32)));
    fields.push(("y".to_owned(), PrimitiveType::I32));
    let mut columns = vec![PrimitiveSlice::I32(x); width - 1];
    columns.push(PrimitiveSlice::I32(y));
    let sink = Cursor::new(Vec::new());
    match dataset {
        Dataset::TTree => {
            let options = WriteOptions::new(BUDGET, unit)
                .unwrap()
                .with_compression(compression);
            let mut writer = MultiFileWriter::new(sink, options).unwrap();
            let tree = writer
                .add_scalar_columns_tree(&writer.root(), b"events", &fields)
                .unwrap();
            writer.append_scalar_columns(&tree, &columns).unwrap();
            writer.finish().unwrap().destination.into_inner()
        }
        Dataset::RNTuple => {
            let options = RNTupleWriteOptions::new(BUDGET, unit, 65_536)
                .unwrap()
                .with_compression(compression);
            let targets: Vec<_> = fields
                .iter()
                .map(|(name, primitive)| RNTupleFieldTarget {
                    name: name.as_bytes(),
                    primitive: *primitive,
                    dimensions: &[],
                })
                .collect();
            let mut writer = RNTupleWriter::new_native(sink, b"events", &targets, options).unwrap();
            let values: Vec<_> = columns.into_iter().map(FieldValues::Scalar).collect();
            writer.append_fields(&values).unwrap();
            writer.finish().unwrap().destination.into_inner()
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Scan {
    Values,
    Rows,
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Checksum {
    entries: i64,
    sum: i64,
}

impl Checksum {
    fn batches(
        &mut self,
        batches: impl Iterator<Item = Result<ScalarBatch<i32>, froot::Error>>,
    ) -> Result<(), froot::Error> {
        for batch in batches {
            for &x in batch?.as_slice() {
                self.add(x);
            }
        }
        Ok(())
    }

    fn rows(
        &mut self,
        rows: impl Iterator<Item = Result<ScanRow, froot::Error>>,
    ) -> Result<(), froot::Error> {
        for row in rows {
            let row = row?;
            if row.get::<i32>("x")? >= 0 {
                self.add(row.get::<i32>("y")?);
            }
        }
        Ok(())
    }

    fn add(&mut self, value: i32) {
        self.entries += 1;
        self.sum += self.entries * i64::from(value);
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Stats {
    reads: usize,
    bytes: usize,
    peak: u64,
}

fn scan(bytes: &[u8], dataset: Dataset, mode: Scan) -> Result<(Checksum, Stats), froot::Error> {
    let source = Source {
        data: MemorySource::new(bytes),
        reads: Cell::new(0),
        bytes: Cell::new(0),
    };
    let file = RootFile::from_source(&source, ReadOptions::with_budget(BUDGET)?)?;
    let reset = || {
        source.reads.set(0);
        source.bytes.set(0);
    };
    let mut check = Checksum::default();
    match dataset {
        Dataset::TTree => {
            let tree = file.tree("events")?;
            reset();
            match mode {
                Scan::Values => check.batches(tree.branch::<i32>("x")?.batches()?)?,
                Scan::Rows => check.rows(tree.rows()?)?,
            }
        }
        Dataset::RNTuple => {
            let ntuple = file.rntuple("events")?;
            reset();
            match mode {
                Scan::Values => check.batches(ntuple.field::<i32>("x")?.batches()?)?,
                Scan::Rows => check.rows(ntuple.rows()?)?,
            }
        }
    }
    Ok((
        check,
        Stats {
            reads: source.reads.get(),
            bytes: source.bytes.get(),
            peak: file.accounting().peak_bytes,
        },
    ))
}

fn main() {
    let samples: usize = std::env::var("FROOT_SAMPLES")
        .map(|s| s.parse().expect("expected a positive sample count"))
        .unwrap_or(if cfg!(debug_assertions) { 1 } else { 7 });
    assert!(
        samples > 0 && samples % 2 == 1,
        "use an odd, positive sample count"
    );
    let x: Vec<_> = (0..ENTRIES).map(|i| (i * 53 % 1999) - 999).collect();
    let y: Vec<_> = (0..ENTRIES).map(|i| i * 97 % 10007).collect();
    let mut values = Checksum::default();
    let mut rows = Checksum::default();
    for (&x, &y) in x.iter().zip(&y) {
        values.add(x);
        if x >= 0 {
            rows.add(y);
        }
    }
    println!("dataset,codec,unit_entries,fields,scan,median_us,reads,bytes,peak_bytes");
    for dataset in [Dataset::TTree, Dataset::RNTuple] {
        for (codec, unit, width, compression) in [
            ("raw", 64, 2, WriteCompression::Raw),
            ("raw", 1024, 2, WriteCompression::Raw),
            ("raw", 8191, 2, WriteCompression::Raw),
            ("raw", 1024, 32, WriteCompression::Raw),
            #[cfg(feature = "zlib")]
            // Keep a full i32 page in one ROOT compression block. A 64 KiB
            // page would leave a one-byte tail and fall back to raw storage.
            (
                "zlib",
                match dataset {
                    Dataset::TTree => 16384,
                    Dataset::RNTuple => 8192,
                },
                2,
                WriteCompression::Zlib { level: 4 },
            ),
        ] {
            let bytes = fixture(dataset, &x, &y, width, unit, compression);
            if compression != WriteCompression::Raw {
                assert!(
                    bytes.len() < width * size_of_val(x.as_slice()),
                    "fixture did not compress"
                );
            }
            for (mode, expected) in [(Scan::Values, &values), (Scan::Rows, &rows)] {
                let (warmup, stats) = scan(&bytes, dataset, mode).unwrap();
                assert_eq!(&warmup, expected);
                let mut times = Vec::with_capacity(samples);
                for _ in 0..samples {
                    let start = Instant::now();
                    let (check, measured) = scan(&bytes, dataset, mode).unwrap();
                    times.push(start.elapsed());
                    assert_eq!(&check, expected);
                    assert_eq!(measured, stats);
                }
                times.sort_unstable();
                let us = times[samples / 2].as_secs_f64() * 1e6;
                println!(
                    "{dataset:?},{codec},{unit},{width},{mode:?},{us:.2},{},{},{}",
                    stats.reads, stats.bytes, stats.peak
                );
            }
        }
    }
}
