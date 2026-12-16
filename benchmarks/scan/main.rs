//! Local TTree scan benchmark. See README.md for the timing boundary.
use froot::io::{ByteSource, MemorySource};
use froot::{
    MultiFileWriter, PrimitiveSlice, PrimitiveType, ReadOptions, RootFile, WriteCompression,
    WriteOptions,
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

fn fixture(
    x: &[i32],
    y: &[i32],
    width: usize,
    basket: usize,
    compression: WriteCompression,
) -> Vec<u8> {
    let options = WriteOptions::new(BUDGET, basket)
        .unwrap()
        .with_compression(compression);
    let mut writer = MultiFileWriter::new(Cursor::new(Vec::new()), options).unwrap();
    let mut fields = vec![("x".to_owned(), PrimitiveType::I32)];
    fields.extend((2..width).map(|i| (format!("aux_{i}"), PrimitiveType::I32)));
    fields.push(("y".to_owned(), PrimitiveType::I32));
    let tree = writer
        .add_scalar_columns_tree(&writer.root(), b"events", &fields)
        .unwrap();
    let mut columns = vec![PrimitiveSlice::I32(x); width - 1];
    columns.push(PrimitiveSlice::I32(y));
    writer.append_scalar_columns(&tree, &columns).unwrap();
    writer.finish().unwrap().destination.into_inner()
}

#[derive(Clone, Copy, Debug)]
enum Scan {
    Branch,
    Rows,
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Checksum {
    entries: i64,
    sum: i64,
}

impl Checksum {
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

fn scan(bytes: &[u8], mode: Scan) -> Result<(Checksum, Stats), froot::Error> {
    let source = Source {
        data: MemorySource::new(bytes),
        reads: Cell::new(0),
        bytes: Cell::new(0),
    };
    let file = RootFile::from_source(&source, ReadOptions::with_budget(BUDGET)?)?;
    let tree = file.tree("events")?;
    source.reads.set(0);
    source.bytes.set(0);
    let mut check = Checksum::default();
    match mode {
        Scan::Branch => {
            for batch in tree.branch::<i32>("x")?.batches()? {
                for &x in batch?.as_slice() {
                    check.add(x);
                }
            }
        }
        Scan::Rows => {
            for row in tree.rows()? {
                let row = row?;
                if row.get::<i32>("x")? >= 0 {
                    check.add(row.get::<i32>("y")?);
                }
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
    let mut branch = Checksum::default();
    let mut rows = Checksum::default();
    for (&x, &y) in x.iter().zip(&y) {
        branch.add(x);
        if x >= 0 {
            rows.add(y);
        }
    }
    println!("codec,basket_entries,branches,scan,median_us,reads,bytes,peak_bytes");
    for (codec, basket, width, compression) in [
        ("raw", 64, 2, WriteCompression::Raw),
        ("raw", 1024, 2, WriteCompression::Raw),
        ("raw", 8191, 2, WriteCompression::Raw),
        ("raw", 1024, 32, WriteCompression::Raw),
        #[cfg(feature = "zlib")]
        ("zlib", 16384, 2, WriteCompression::Zlib { level: 4 }),
    ] {
        let bytes = fixture(&x, &y, width, basket, compression);
        for (mode, expected) in [(Scan::Branch, &branch), (Scan::Rows, &rows)] {
            let (warmup, stats) = scan(&bytes, mode).unwrap();
            assert_eq!(&warmup, expected);
            let mut times = Vec::with_capacity(samples);
            for _ in 0..samples {
                let start = Instant::now();
                let (check, measured) = scan(&bytes, mode).unwrap();
                times.push(start.elapsed());
                assert_eq!(&check, expected);
                assert_eq!(measured, stats);
            }
            times.sort_unstable();
            let us = times[samples / 2].as_secs_f64() * 1e6;
            println!(
                "{codec},{basket},{width},{mode:?},{us:.2},{},{},{}",
                stats.reads, stats.bytes, stats.peak
            );
        }
    }
}
