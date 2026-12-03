use froot::{
    DecoderRegistry, EncodeTarget, EncoderRegistry, FileWriter, ReadOptions, RegistrationPolicy,
    RootFile, WriteOptions,
};
use froot_custom_streamer_consumer::{Codec, NAME, register_decoder, register_encoder};
use std::{error::Error, fs::File};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().collect();
    let input = RootFile::open(&args[1], ReadOptions::with_budget(500_000)?)?;
    let destination = File::create(&args[2])?;
    let from = args[3].parse()?;
    let to = args[4].parse()?;
    let mut decoders = DecoderRegistry::standard();
    register_decoder(
        &mut decoders,
        from,
        Codec::default(),
        RegistrationPolicy::RejectConflict,
    )?;
    let mut encoders = EncoderRegistry::standard();
    register_encoder(
        &mut encoders,
        to,
        Codec::default(),
        RegistrationPolicy::RejectConflict,
    )?;
    let target = EncodeTarget::objectwise(NAME, to);
    let options = WriteOptions::new(500_000, 3)?;
    let keys = input.key_catalog();
    if args[5] == "object" {
        let key = keys.key_latest(b"record")?.ok_or("missing object")?;
        let plan = input.prepare_object(&key, &decoders)?;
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
        let plan = tree.prepare_with_registry(&field, &decoders)?;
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
