use froot::{
    DecoderRegistry, EncodeTarget, EncoderRegistry, FileWriter, ReadOptions, RootFile, WriteOptions,
};
use std::{error::Error, fs::File};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().collect();
    let source = RootFile::open(&args[1], ReadOptions::with_budget(500_000)?)?;
    let keys = source.key_catalog();
    let name = args[4].as_bytes();
    let element = match args[5].as_str() {
        "p4s" => EncodeTarget::objectwise(b"TLorentzVector", 4),
        "v3s" => EncodeTarget::objectwise(b"TVector3", 3),
        _ => return Err("unqualified element class".into()),
    };
    let target = EncodeTarget::objectwise(b"TClonesArray", 4);
    let mut encoders = EncoderRegistry::standard();
    encoders.register_clones(element, 8, 64)?;
    let options = WriteOptions::new(500_000, 3)?;
    let destination = File::create(&args[2])?;
    if args[3] == "object" {
        let key = keys.key_latest(name)?.ok_or("missing input object")?;
        let plan = source.prepare_object(&key, &DecoderRegistry::standard())?;
        let value = source.load_object(&plan)?;
        let mut writer = FileWriter::new_object(destination, name, target, &encoders, options)
            .map_err(|failure| failure.error)?;
        writer.write_object(value.record())?;
        writer.finish().map_err(|failure| failure.error)?;
    } else {
        let count: u64 = args[6].parse()?;
        let key = keys.key_latest(b"events")?.ok_or("missing input tree")?;
        let tree = source.open_tree(&key)?;
        let field = tree
            .schema()
            .field_named(name)?
            .ok_or("missing input field")?;
        let plan = tree.prepare(&field)?;
        let mut writer =
            FileWriter::new_record_tree(destination, b"events", name, target, &encoders, options)
                .map_err(|failure| failure.error)?;
        for batch in plan.reader(0..count, 4, 10_000)?.batches() {
            writer.append_records(batch?.column(plan.field())?.as_record()?)?;
            if args[7] == "flush" {
                writer.flush()?;
            }
        }
        writer.finish().map_err(|failure| failure.error)?;
    }
    Ok(())
}
