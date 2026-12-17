//! Local end-to-end row skims. See README.md for the timing boundary.
mod fixture;

use fixture::{BUDGET, Dataset, fixture};
use froot::{ReadOptions, RootFile, ScanRow, WriteCompression, io::MemorySource};
use std::{fs, path::Path, time::Instant};

const ENTRIES: i32 = 16_387;

fn skim(data: &[u8], dataset: Dataset, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let file = RootFile::from_source(MemorySource::new(data), ReadOptions::with_budget(BUDGET)?)?;
    let mut output = froot::create(path)?;
    match dataset {
        Dataset::TTree => {
            let source = file.tree("events")?;
            let mut target = output.create_tree("events", source.schema())?;
            for row in source.rows()? {
                let row = row?;
                if row.get::<i32>("x")? % 2 == 0 {
                    target.append(&row)?;
                }
            }
        }
        Dataset::RNTuple => {
            let source = file.rntuple("events")?;
            let mut target = output.create_rntuple("events", source.schema())?;
            for row in source.rows()? {
                let row = row?;
                if row.get::<i32>("x")? % 2 == 0 {
                    target.append(&row)?;
                }
            }
        }
    }
    output.finish()?;
    Ok(())
}

fn verify(rows: impl Iterator<Item = Result<ScanRow, froot::Error>>, width: usize) {
    let mut expected = (0..ENTRIES).step_by(2);
    for row in rows {
        let row = row.unwrap();
        let x = expected.next().unwrap();
        assert_eq!(row.schema().len(), width);
        assert_eq!(row.get::<i32>("x").unwrap(), x);
        assert_eq!(row.get::<i32>("y").unwrap(), -x);
        for field in row.schema().fields().skip(1).take(width - 2) {
            assert_eq!(row.get::<i32>(field.name()).unwrap(), x);
        }
    }
    assert_eq!(expected.next(), None);
}

fn main() {
    let samples = fixture::samples();
    let dir = std::env::temp_dir().join(format!("froot-skim-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("selected.root");
    let x: Vec<_> = (0..ENTRIES).collect();
    let y: Vec<_> = x.iter().map(|v| -v).collect();
    println!("dataset,fields,median_us");
    for dataset in [Dataset::TTree, Dataset::RNTuple] {
        for width in [2, 32] {
            let data = fixture(dataset, &x, &y, width, 1024, WriteCompression::Raw);
            let mut times = Vec::with_capacity(samples);
            for i in 0..=samples {
                let start = Instant::now();
                skim(&data, dataset, &path).unwrap();
                let elapsed = start.elapsed();
                if i != 0 {
                    times.push(elapsed);
                }
                let file = froot::open(&path).unwrap();
                match dataset {
                    Dataset::TTree => verify(file.tree("events").unwrap().rows().unwrap(), width),
                    Dataset::RNTuple => {
                        verify(file.rntuple("events").unwrap().rows().unwrap(), width)
                    }
                }
                drop(file);
                fs::remove_file(&path).unwrap();
            }
            times.sort_unstable();
            let us = times[samples / 2].as_secs_f64() * 1e6;
            println!("{dataset:?},{width},{us:.2}");
        }
    }
    fs::remove_dir(dir).unwrap();
}
