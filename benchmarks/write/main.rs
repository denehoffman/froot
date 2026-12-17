//! Public writer throughput. See README.md for the timing boundary.
use froot::io::MemorySource;
use froot::{
    CancellationToken, FieldValues, FileWriter, MultiFileWriter, PrimitiveSlice, PrimitiveType,
    RNTupleFieldTarget, RNTupleWriteOptions, RNTupleWriter, ReadOptions, RootFile,
    WriteCompression, WriteOptions,
};
use std::io::Cursor;
use std::time::Instant;

const ENTRIES: usize = 262_147;
const BUDGET: u64 = 64 << 20;

#[derive(Clone, Copy, Debug)]
enum Dataset {
    ScalarTree,
    ScalarTreeWithToken,
    TTree,
    RNTuple,
}

struct Input {
    x: Vec<i32>,
    y: Vec<f32>,
}

struct Output {
    bytes: Vec<u8>,
    peak: u64,
}

impl Input {
    fn write(
        &self,
        dataset: Dataset,
        compression: WriteCompression,
        unit: usize,
        batch: usize,
    ) -> Output {
        let sink = Cursor::new(Vec::new());
        let columns = self.x.chunks(batch).zip(self.y.chunks(batch));
        let options = || {
            WriteOptions::new(BUDGET, unit)
                .unwrap()
                .with_compression(compression)
        };
        let (bytes, budget) = match dataset {
            Dataset::ScalarTree | Dataset::ScalarTreeWithToken => {
                let mut options = options();
                if matches!(dataset, Dataset::ScalarTreeWithToken) {
                    options = options.with_cancellation(CancellationToken::new());
                }
                let mut writer = FileWriter::new(sink, b"events", b"x", options).unwrap();
                let budget = writer.memory_budget();
                for x in self.x.chunks(batch) {
                    writer.append(x).unwrap();
                }
                (writer.finish().unwrap().destination.into_inner(), budget)
            }
            Dataset::TTree => {
                let mut writer = MultiFileWriter::new(sink, options()).unwrap();
                let tree = writer
                    .add_scalar_columns_tree(
                        &writer.root(),
                        b"events",
                        &[("x", PrimitiveType::I32), ("y", PrimitiveType::F32)],
                    )
                    .unwrap();
                let budget = writer.memory_budget();
                for (x, y) in columns {
                    writer
                        .append_scalar_columns(
                            &tree,
                            &[PrimitiveSlice::I32(x), PrimitiveSlice::F32(y)],
                        )
                        .unwrap();
                }
                (writer.finish().unwrap().destination.into_inner(), budget)
            }
            Dataset::RNTuple => {
                let options = RNTupleWriteOptions::new(BUDGET, unit, 65_536)
                    .unwrap()
                    .with_compression(compression);
                let fields = [
                    RNTupleFieldTarget {
                        name: b"x",
                        primitive: PrimitiveType::I32,
                        dimensions: &[],
                    },
                    RNTupleFieldTarget {
                        name: b"y",
                        primitive: PrimitiveType::F32,
                        dimensions: &[],
                    },
                ];
                let mut writer =
                    RNTupleWriter::new_native(sink, b"events", &fields, options).unwrap();
                let budget = writer.memory_budget();
                for (x, y) in columns {
                    writer
                        .append_fields(&[
                            FieldValues::Scalar(PrimitiveSlice::I32(x)),
                            FieldValues::Scalar(PrimitiveSlice::F32(y)),
                        ])
                        .unwrap();
                }
                (writer.finish().unwrap().destination.into_inner(), budget)
            }
        };
        Output {
            bytes,
            peak: budget.snapshot().peak_bytes,
        }
    }

    fn check(&self, dataset: Dataset, output: &Output) {
        let file = RootFile::from_source(
            MemorySource::new(&output.bytes),
            ReadOptions::with_budget(BUDGET).unwrap(),
        )
        .unwrap();
        match dataset {
            Dataset::ScalarTree | Dataset::ScalarTreeWithToken | Dataset::TTree => {
                let tree = file.tree("events").unwrap();
                let x = tree.branch::<i32>("x").unwrap();
                assert!(x.into_iter().map(Result::unwrap).eq(self.x.iter().copied()));
                if matches!(dataset, Dataset::TTree) {
                    let y = tree.branch::<f32>("y").unwrap();
                    assert!(y.into_iter().map(Result::unwrap).eq(self.y.iter().copied()));
                }
            }
            Dataset::RNTuple => {
                let ntuple = file.rntuple("events").unwrap();
                let x = ntuple.field::<i32>("x").unwrap();
                let y = ntuple.field::<f32>("y").unwrap();
                assert!(x.into_iter().map(Result::unwrap).eq(self.x.iter().copied()));
                assert!(y.into_iter().map(Result::unwrap).eq(self.y.iter().copied()));
            }
        }
    }
}

fn main() {
    let samples: usize = std::env::var("FROOT_SAMPLES")
        .map(|s| s.parse().expect("expected a positive sample count"))
        .unwrap_or(if cfg!(debug_assertions) { 1 } else { 7 });
    assert!(
        samples > 0 && samples % 2 == 1,
        "use an odd, positive sample count"
    );
    let input = match std::env::var("FROOT_INPUT").as_deref().unwrap_or("cyclic") {
        "cyclic" => Input {
            x: (0..ENTRIES).map(|i| (i * 53 % 1999) as i32 - 999).collect(),
            y: (0..ENTRIES)
                .map(|i| (i * 97 % 4093) as f32 * 0.25)
                .collect(),
        },
        "mixed" => {
            // A monotonic event number and a float with a noisy mantissa.
            let mut state = 17u32;
            Input {
                x: (0..ENTRIES as i32).collect(),
                y: (0..ENTRIES)
                    .map(|_| {
                        state ^= state << 13;
                        state ^= state >> 17;
                        state ^= state << 5;
                        f32::from_bits(0x3f80_0000 | (state & 0x007f_ffff))
                    })
                    .collect(),
            }
        }
        _ => panic!("FROOT_INPUT must be cyclic or mixed"),
    };
    // Optional independent ROOT readback, always outside the timed region.
    let export = std::env::var_os("FROOT_BENCH_OUTPUT").map(std::path::PathBuf::from);
    if let Some(dir) = &export {
        std::fs::create_dir(dir).unwrap();
    }
    println!("dataset,codec,unit_entries,append_entries,median_us,file_bytes,peak_bytes");
    for dataset in [
        Dataset::ScalarTree,
        Dataset::ScalarTreeWithToken,
        Dataset::TTree,
        Dataset::RNTuple,
    ] {
        for (codec, compression, unit, batch) in [
            ("raw", WriteCompression::Raw, 8192, ENTRIES),
            ("raw", WriteCompression::Raw, 8192, 1024),
            #[cfg(feature = "zlib")]
            ("zlib", WriteCompression::Zlib { level: 4 }, 8192, ENTRIES),
            #[cfg(feature = "zlib")]
            ("zlib", WriteCompression::Zlib { level: 4 }, 16384, ENTRIES),
            #[cfg(feature = "zlib")]
            (
                "zlib-1",
                WriteCompression::Zlib { level: 1 },
                16384,
                ENTRIES,
            ),
            #[cfg(feature = "zlib")]
            (
                "zlib-9",
                WriteCompression::Zlib { level: 9 },
                16384,
                ENTRIES,
            ),
            #[cfg(feature = "lz4")]
            ("lz4", WriteCompression::Lz4, 16384, ENTRIES),
            #[cfg(feature = "zstd")]
            (
                "zstd-5",
                WriteCompression::Zstd { level: 5 },
                16384,
                ENTRIES,
            ),
        ] {
            if matches!(dataset, Dataset::ScalarTreeWithToken)
                && !matches!(compression, WriteCompression::Raw)
            {
                continue;
            }
            let write = || input.write(dataset, compression, unit, batch);
            let warmup = write();
            input.check(dataset, &warmup);
            if let Some(dir) = &export {
                let name = format!("{dataset:?}-{codec}-{unit}-{batch}.root");
                std::fs::write(dir.join(name), &warmup.bytes).unwrap();
            }
            let mut times = Vec::with_capacity(samples);
            for _ in 0..samples {
                let start = Instant::now();
                let output = write();
                times.push(start.elapsed());
                assert_eq!(output.bytes.len(), warmup.bytes.len());
                assert!(output.bytes == warmup.bytes);
                assert_eq!(output.peak, warmup.peak);
            }
            times.sort_unstable();
            let us = times[samples / 2].as_secs_f64() * 1e6;
            println!(
                "{dataset:?},{codec},{unit},{batch},{us:.2},{},{}",
                warmup.bytes.len(),
                warmup.peak
            );
        }
    }
}
