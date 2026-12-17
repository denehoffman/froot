//! Repeat the ROOT-generated four-vector events to fill many ordinary batches.
use super::{BUDGET, Checksum, Source, Stats, report};
use froot::io::MemorySource;
use froot::{
    Column, EncodeTarget, EncoderRegistry, Error, FileWriter, ReadOptions, RootFile,
    WriteCompression, WriteOptions,
};
use std::{cell::Cell, io::Cursor};

const LENGTHS: [usize; 9] = [0, 3, 1, 5, 0, 2, 4, 1, 0];
const REPEATS: usize = 4097;
const BASKET: usize = 256;

fn fixture(compression: WriteCompression) -> Vec<u8> {
    let bytes = include_bytes!("../../tests/fixtures/clones_dense/dense.root");
    let file = RootFile::from_source(
        MemorySource::new(&bytes[..]),
        ReadOptions::with_budget(BUDGET).unwrap(),
    )
    .unwrap();
    let tree = file.tree("events").unwrap();
    let selection = tree.select(["p4s"]).unwrap();
    let batch = selection.batches().unwrap().next().unwrap().unwrap();
    assert_eq!(batch.len(), LENGTHS.len());
    let records = batch.branch_column("p4s").unwrap().as_record().unwrap();
    let mut registry = EncoderRegistry::standard();
    registry
        .register_clones(EncodeTarget::objectwise(b"TLorentzVector", 4), 5, 64)
        .unwrap();
    let mut writer = FileWriter::new_record_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"p4s",
        EncodeTarget::objectwise(b"TClonesArray", 4),
        &registry,
        WriteOptions::new(BUDGET, BASKET)
            .unwrap()
            .with_compression(compression),
    )
    .map_err(|err| err.error)
    .unwrap();
    for _ in 0..REPEATS {
        writer.append_records(records).unwrap();
    }
    writer
        .finish()
        .map_err(|err| err.error)
        .unwrap()
        .destination
        .into_inner()
}

fn accumulate(
    check: &mut Checksum,
    entries: impl Iterator<Item = u64>,
    column: Column<'_>,
) -> Result<(), Error> {
    let record = column.as_record()?;
    let elements = record
        .column(&record.field_named(b"elements")?.unwrap())?
        .as_sequence()?;
    let vectors = elements.elements();
    let energies = vectors
        .column(&vectors.field_named(b"fE")?.unwrap())?
        .as_f64()?;
    for (entry, pair) in entries.zip(elements.offsets().windows(2)) {
        if entry % 10 == 0 {
            check.add(entry as i32);
            for &e in &energies[pair[0]..pair[1]] {
                check.add((e * 4.) as i32);
            }
        }
    }
    Ok(())
}

fn scan(data: &[u8], keep: Option<&[u64]>) -> Result<(Checksum, Stats), Error> {
    let source = Source {
        data: MemorySource::new(data),
        reads: Cell::new(0),
        bytes: Cell::new(0),
    };
    let file = RootFile::from_source(&source, ReadOptions::with_budget(BUDGET)?)?;
    let tree = file.tree("events")?;
    source.reads.set(0);
    source.bytes.set(0);
    let selected = tree.select(["p4s"])?;
    let mut check = Checksum::default();
    if let Some(ids) = keep {
        for batch in selected.batches_for(ids)? {
            let batch = batch?;
            accumulate(
                &mut check,
                batch.entries().iter().copied(),
                batch.branch_column("p4s")?,
            )?;
        }
    } else {
        for batch in selected.batches()? {
            let batch = batch?;
            accumulate(&mut check, batch.entry_range(), batch.branch_column("p4s")?)?;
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

pub(super) fn run(samples: usize) {
    // Every basket contains survivors. This isolates avoided deserialization.
    let keep: Vec<_> = (0..(LENGTHS.len() * REPEATS) as u64).step_by(10).collect();
    let mut expected = Checksum::default();
    for &entry in &keep {
        expected.add(entry as i32);
        let event = entry as usize % LENGTHS.len();
        for slot in 0..LENGTHS[event] {
            expected.add((event * 400 + slot * 4 + 41) as i32);
        }
    }
    for (codec, compression) in [
        ("raw", WriteCompression::Raw),
        #[cfg(feature = "zlib")]
        ("zlib", WriteCompression::Zlib { level: 4 }),
    ] {
        let bytes = fixture(compression);
        for (name, ids) in [("Clones", None), ("ClonesSelected", Some(keep.as_slice()))] {
            report(
                &format!("TTree,{codec},{BASKET},1,{name}"),
                samples,
                &expected,
                || scan(&bytes, ids),
            );
        }
    }
}
