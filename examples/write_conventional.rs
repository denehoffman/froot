#[path = "../tests/fixtures/conventional_records/declarations.rs"]
mod declarations;

use froot::{DecoderRegistry, EncodeTarget, FileWriter, ReadOptions, RootFile, WriteOptions};
use std::{error::Error, fs::File};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().collect();
    let input = RootFile::open(&args[1], ReadOptions::with_budget(500_000)?)?;
    let keys = input.key_catalog();
    let target = EncodeTarget::objectwise(b"RunEvent", 1);
    let encoders = declarations::encoders()?;
    if args[3] == "skim" {
        let events = input.tree("events")?;
        let mut output = froot::create(&args[2])?;
        let mut skim = output.create_tree_with_registry("events", events.schema(), &encoders)?;
        for row in events.rows()? {
            skim.append(&row?)?;
        }
        output.finish()?;
        return Ok(());
    }

    let destination = File::create(&args[2])?;
    let options = WriteOptions::new(500_000, 3)?;
    if args[3] == "object" {
        let key = keys.key_latest(b"record")?.ok_or("missing object")?;
        let plan = input.prepare_object(&key, &DecoderRegistry::standard())?;
        let value = input.load_object(&plan)?;
        let mut writer = FileWriter::new_object(destination, b"record", target, &encoders, options)
            .map_err(|failure| failure.error)?;
        writer.write_object(value.record())?;
        writer.finish().map_err(|failure| failure.error)?;
    } else {
        let key = keys.key_latest(b"events")?.ok_or("missing tree")?;
        let tree = input.open_tree(&key)?;
        let field = tree
            .schema()
            .field_named(b"record")?
            .ok_or("missing field")?;
        let plan = tree.prepare(&field)?;
        let mut writer = FileWriter::new_record_tree(
            destination,
            b"events",
            b"record",
            target,
            &encoders,
            options,
        )
        .map_err(|failure| failure.error)?;
        for batch in plan.reader(0..7, 2, 10_000)?.batches() {
            writer.append_records(batch?.column(plan.field())?.as_record()?)?;
        }
        writer.finish().map_err(|failure| failure.error)?;
    }
    Ok(())
}
