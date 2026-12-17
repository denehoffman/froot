//! Local TTree and RNTuple scan benchmark. See README.md for the timing boundary.
use froot::io::{ByteSource, MemorySource};
mod clones;
mod fixture;
mod groups;
use fixture::{BUDGET, Dataset, fixture};
use froot::{ReadOptions, RootFile, ScalarBatch, ScanRow, WriteCompression};
use std::cell::Cell;
use std::io;
use std::time::Instant;

const ENTRIES: i32 = 262_147;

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
    let samples = fixture::samples();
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
                report(
                    &format!("{dataset:?},{codec},{unit},{width},{mode:?}"),
                    samples,
                    expected,
                    || scan(&bytes, dataset, mode),
                );
            }
        }
    }
    clones::run(samples);
    groups::run(samples);
}

fn report(
    label: &str,
    samples: usize,
    expected: &Checksum,
    scan: impl Fn() -> Result<(Checksum, Stats), froot::Error>,
) {
    let (warmup, stats) = scan().unwrap();
    assert_eq!(&warmup, expected);
    let mut times = Vec::with_capacity(samples);
    for _ in 0..samples {
        let start = Instant::now();
        let (check, measured) = scan().unwrap();
        times.push(start.elapsed());
        assert_eq!(&check, expected);
        assert_eq!(measured, stats);
    }
    times.sort_unstable();
    let us = times[samples / 2].as_secs_f64() * 1e6;
    println!(
        "{label},{us:.2},{},{},{}",
        stats.reads, stats.bytes, stats.peak
    );
}
