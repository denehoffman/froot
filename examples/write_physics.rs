use froot::io::MemorySource;
use froot::{
    DecoderRegistry, EncodeTarget, EncoderRegistry, FileWriter, ReadOptions, RootFile, WriteOptions,
};
use std::{error::Error, fs::File};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().collect();
    let name = args[3].as_bytes();
    let (class, version) = if name == b"p4" {
        (b"TLorentzVector".as_slice(), 4)
    } else {
        (b"TVector3".as_slice(), 3)
    };
    let target = EncodeTarget::objectwise(class, version);
    let registry = EncoderRegistry::standard();
    let options = WriteOptions::new(300_000, 7)?;
    let destination = File::create(&args[1])?;
    if args[2] == "object" {
        let source = RootFile::from_source(
            MemorySource::new(include_bytes!("../tests/fixtures/physics/physics.root").as_slice()),
            ReadOptions::with_budget(300_000)?,
        )?;
        let keys = source.key_catalog();
        let plan = source.prepare_object(
            &keys.key_latest(name)?.unwrap(),
            &DecoderRegistry::standard(),
        )?;
        let input = source.load_object(&plan)?;
        let mut writer = FileWriter::new_object(destination, name, target, &registry, options)
            .map_err(|failure| failure.error)?;
        writer.write_object(input.record())?;
        writer.finish().map_err(|failure| failure.error)?;
    } else {
        let count = args[4].parse::<u64>()?;
        let source = RootFile::from_source(
            MemorySource::new(
                include_bytes!("../tests/fixtures/physics_events/events.root").as_slice(),
            ),
            ReadOptions::with_budget(300_000)?,
        )?;
        let keys = source.key_catalog();
        let tree = source.open_tree(&keys.key_latest(b"events")?.unwrap())?;
        let plan = tree.prepare(&tree.schema().field_named(name)?.unwrap())?;
        let mut reader = plan.reader(0..count, 5, 10_000)?;
        let mut writer =
            FileWriter::new_record_tree(destination, b"events", name, target, &registry, options)
                .map_err(|failure| failure.error)?;
        for batch in reader.batches() {
            let batch = batch?;
            writer.append_records(batch.column(plan.field())?.as_record()?)?;
            if args[5] == "flush" {
                writer.flush()?;
            }
        }
        writer.finish().map_err(|failure| failure.error)?;
    }
    Ok(())
}
