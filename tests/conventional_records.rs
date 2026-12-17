use froot::io::MemorySource;
use froot::{
    DecoderInterpretation, DecoderRegistry, ErrorKind, MetadataPolicy, ReadOptions, RecordView,
    RegistrationPolicy, RootFile,
};
#[path = "fixtures/conventional_records/declarations.rs"]
mod declarations;

const RECORDS: &[u8] = include_bytes!("fixtures/conventional_records/records.root");

fn source() -> RootFile<MemorySource<&'static [u8]>> {
    RootFile::from_source(
        MemorySource::new(RECORDS),
        ReadOptions::with_budget(500_000).unwrap(),
    )
    .unwrap()
}

fn check(record: RecordView<'_>, row: i32) {
    let field = |name: &[u8]| record.field_named(name).unwrap().unwrap();
    assert_eq!(record.i32(&field(b"ordinal")).unwrap(), row * 13 - 37);
    let energy = if row == 3 {
        -0.0
    } else {
        f64::from(row) + 0.125
    };
    assert_eq!(
        record.f64(&field(b"energy")).unwrap().to_bits(),
        energy.to_bits()
    );
    let base = record.record(&field(b"RunBase")).unwrap();
    assert_eq!(
        base.i32(&base.field_named(b"run").unwrap().unwrap())
            .unwrap(),
        100 - row
    );
    let object = base
        .record(&base.field_named(b"TObject").unwrap().unwrap())
        .unwrap();
    assert_eq!(
        object
            .u32(&object.field_named(b"fUniqueID").unwrap().unwrap())
            .unwrap(),
        700 + row as u32
    );
    let point = record.record(&field(b"point")).unwrap();
    assert_eq!(
        point
            .u32(&point.field_named(b"channel").unwrap().unwrap())
            .unwrap(),
        0x8000_0000 + row as u32
    );
    assert_eq!(
        point
            .f64(&point.field_named(b"x").unwrap().unwrap())
            .unwrap(),
        f64::from(row) + 0.25
    );
}

#[test]
fn standard_registry_interprets_ordinary_bases_members_and_embedded_records() {
    let source = source();
    let keys = source.key_catalog();
    let key = keys.key_latest(b"record").unwrap().unwrap();
    let plan = source
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    assert_eq!(plan.interpretation(), DecoderInterpretation::Conventional);
    let loaded = source.load_object(&plan).unwrap();
    drop(source);
    check(loaded.record(), 3);
    assert_eq!(
        plan.catalog()
            .resolve(b"RunBase", Some(2))
            .unwrap()
            .version(),
        2
    );
    assert_eq!(
        plan.catalog()
            .resolve(b"HitPoint", Some(3))
            .unwrap()
            .version(),
        3
    );
}

#[test]
fn strict_mode_requires_exact_approval_for_each_unregistered_child() {
    let source = source();
    let keys = source.key_catalog();
    let key = keys.key_latest(b"record").unwrap().unwrap();
    let mut registry = DecoderRegistry::standard();
    registry.set_metadata_policy(MetadataPolicy::Strict);
    registry.approve_conventional(b"RunEvent", 1, 0).unwrap();
    for (name, version, checksum) in [
        (b"RunEvent".as_slice(), 1, 1_851_559_961),
        (b"RunBase", 2, 109_520_510),
        (b"HitPoint", 3, 1_428_181_341),
    ] {
        let error = source.prepare_object(&key, &registry).err().unwrap();
        assert_eq!(error.object_context().unwrap().source.name(), name);
        registry
            .approve_conventional(name, version, checksum)
            .unwrap();
    }

    let tree = source
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"record").unwrap().unwrap();
    let plan = tree.prepare_with_registry(&field, &registry).unwrap();
    assert_eq!(
        plan.interpretation(),
        Some(DecoderInterpretation::Conventional)
    );
    drop(registry);
    let mut reader = plan.reader(0..7, 2, 10_000).unwrap();
    let mut rows = 0;
    for batch in reader.batches() {
        let batch = batch.unwrap();
        let records = batch.column(plan.field()).unwrap().as_record().unwrap();
        for row in 0..records.len() {
            check(
                records.row(row).unwrap(),
                batch.entry_at(row).unwrap() as i32,
            );
            rows += 1;
        }
    }
    assert_eq!(rows, 7);
}

struct RefusingDecoder;
impl froot::DecoderFactory for RefusingDecoder {
    fn prepare(
        &self,
        request: &froot::DecodeRequest<'_>,
    ) -> Result<froot::PreparedDecoder, froot::Error> {
        Err(request.error(
            ErrorKind::Configuration,
            "selected explicit test registration",
        ))
    }
}

#[test]
fn registrations_and_custom_only_claims_preempt_conventional_interpretation() {
    let source = source();
    let keys = source.key_catalog();
    let key = keys.key_latest(b"record").unwrap().unwrap();
    let mut registry = DecoderRegistry::standard();
    registry.require_registration(b"RunEvent").unwrap();
    let refusal = source.prepare_object(&key, &registry).err().unwrap();
    assert_eq!(refusal.kind, ErrorKind::Unsupported);
    assert_eq!(refusal.context, "no exact decoder for custom-only class");
    registry
        .register(
            b"RunEvent",
            1,
            std::rc::Rc::new(RefusingDecoder),
            RegistrationPolicy::RejectConflict,
        )
        .unwrap();
    let refusal = source.prepare_object(&key, &registry).err().unwrap();
    assert_eq!(refusal.kind, ErrorKind::Configuration);
    assert_eq!(refusal.context, "selected explicit test registration");
    // The original fixture used this float member to exercise unsupported types.
    assert_eq!(
        source
            .record("unsupported")
            .unwrap()
            .get::<f32>("value")
            .unwrap(),
        1.25
    );
}

#[test]
fn child_framing_is_checked_against_the_prepared_catalog_version() {
    let original = source();
    let keys = original.key_catalog();
    let key = keys.key_latest(b"record").unwrap().unwrap();
    let mut bytes = RECORDS.to_vec();
    let base = key.offset() as usize + key.key_bytes() as usize + 6;
    let base_count = u32::from_be_bytes(bytes[base..base + 4].try_into().unwrap());
    assert_ne!(base_count & 0x4000_0000, 0);
    let point_version = base + 4 + (base_count & 0x3fff_ffff) as usize + 4 + 8 + 4;
    assert_eq!(&bytes[point_version..point_version + 2], &[0, 3]);
    bytes[point_version + 1] = 2;
    let source = RootFile::from_source(
        MemorySource::new(bytes.as_slice()),
        ReadOptions::with_budget(500_000).unwrap(),
    )
    .unwrap();
    let keys = source.key_catalog();
    let key = keys.key_latest(b"record").unwrap().unwrap();
    let plan = source
        .prepare_object(&key, &DecoderRegistry::standard())
        .unwrap();
    let baseline = source.accounting().retained_bytes;
    let error = source.load_object(&plan).err().unwrap();
    let context = error.object_context().unwrap();
    assert_eq!(context.source.name(), b"HitPoint");
    assert_eq!(context.observed_version, Some(2));
    assert_eq!(source.accounting().retained_bytes, baseline);
}

#[test]
fn conventional_writer_keeps_nested_declarations_and_cross_basket_values() {
    use froot::{EncodeTarget, FileWriter, WriteOptions};
    let input = source();
    let keys = input.key_catalog();
    let tree = input
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"record").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut writer = FileWriter::new_record_tree(
        std::io::Cursor::new(Vec::new()),
        b"events",
        b"record",
        EncodeTarget::objectwise(b"RunEvent", 1),
        &declarations::encoders().unwrap(),
        WriteOptions::new(500_000, 3).unwrap(),
    )
    .map_err(|failure| failure.error)
    .unwrap();
    for batch in plan.reader(0..7, 2, 10_000).unwrap().batches() {
        let batch = batch.unwrap();
        writer
            .append_records(batch.column(plan.field()).unwrap().as_record().unwrap())
            .unwrap();
    }
    let output = writer.finish().map_err(|failure| failure.error).unwrap();
    assert_eq!(output.entries, 7);
    let output = RootFile::from_source(
        MemorySource::new(output.destination.into_inner()),
        ReadOptions::with_budget(500_000).unwrap(),
    )
    .unwrap();
    let keys = output.key_catalog();
    let tree = output
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"record").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let catalog = plan.source_class().unwrap().catalog();
    assert_eq!(
        catalog.resolve(b"RunBase", Some(2)).unwrap().checksum(),
        Some(109_520_510)
    );
    assert_eq!(
        catalog.resolve(b"HitPoint", Some(3)).unwrap().checksum(),
        Some(1_428_181_341)
    );
    let mut reader = plan.reader(4..7, 3, 10_000).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    let records = batch.column(plan.field()).unwrap().as_record().unwrap();
    for row in 0..3 {
        check(records.row(row).unwrap(), 4 + row as i32);
    }
}

#[test]
fn read_record_members_by_literal_name_or_nested_path() -> Result<(), froot::Error> {
    let file = source();
    let event = file.record("record")?;
    assert_eq!(event.source_class().name(), b"RunEvent");
    assert_eq!(event.get::<i32>("ordinal")?, 2);
    assert_eq!(event.get::<f64>(["point", "x"])?, 3.25);
    assert_eq!(event.get::<i32>(["RunBase", "run"])?, 97);
    assert_eq!(event.get::<u32>(["RunBase", "TObject", "fUniqueID"])?, 703);
    assert!(event.get::<u32>("ordinal").is_err());
    assert!(event.get::<i32>("point").is_err());
    assert!(event.get::<f64>(["energy", "x"]).is_err());
    assert!(event.get::<i32>([] as [&str; 0]).is_err());
    let missing = event.get::<f64>("point.x").unwrap_err();
    assert_eq!(missing.field_name(), Some(b"point.x".as_slice()));
    let dir = file.root_directory();
    let key = dir.key_exact(b"record", 1)?.unwrap();
    let other = source();
    assert_eq!(
        other.record_at(&key).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    let copy = dir.record_at(&key)?;
    let field = String::from("ordinal");
    assert_eq!(copy.get::<i32>(&field)?, 2);
    assert!(copy.array("ordinal").is_err());
    assert_eq!(copy.get::<f64>([b"point".as_slice(), b"x"])?, 3.25);

    let mut registry = DecoderRegistry::standard();
    registry.set_metadata_policy(MetadataPolicy::Strict);
    assert_eq!(
        file.record_with_registry("record", &registry)
            .err()
            .unwrap()
            .kind,
        ErrorKind::Unsupported
    );
    let tree = file.tree("events")?;
    for (index, row) in tree.rows()?.enumerate() {
        let row = row?;
        let record = row.record("record")?;
        assert_eq!(record.get::<f64>(["point", "x"])?, index as f64 + 0.25);
        assert_eq!(record.get::<i32>(b"ordinal")?, index as i32 * 13 - 37);
    }
    drop(file);
    assert_eq!(event.get::<f64>("energy")?.to_bits(), (-0.0f64).to_bits());
    Ok(())
}

const MEASUREMENTS: &[u8] = include_bytes!("fixtures/conventional_records/measurements.root");

fn check_measurements(sample: RecordView<'_>, row: i32) -> Result<(), froot::Error> {
    use froot::PrimitiveSlice;
    assert_eq!(sample.get::<bool>("valid")?, row % 2 == 0);
    assert_eq!(sample.get::<i8>("sign")?, -7);
    assert_eq!(sample.get::<u8>("mask")?, 215);
    assert_eq!(sample.get::<i16>("charge")?, -12000);
    assert_eq!(sample.get::<u16>("count")?, 52000);
    assert_eq!(sample.get::<i32>("index")?, row - 123456);
    assert_eq!(sample.get::<u32>("flags")?, 0x8000_0001);
    assert_eq!(sample.get::<i64>("delta")?, -9_007_199_254_740_993);
    assert_eq!(sample.get::<u64>("event")?, 0xf000_0000_0000_0001);
    assert_eq!(sample.get::<f32>("weight")?.to_bits(), (-0.0f32).to_bits());
    assert_eq!(sample.get::<f64>("energy")?, 10.125);
    assert_eq!(sample.get::<f64>(["first", "x"])?, row as f64 + 0.25);
    assert_eq!(sample.get::<f64>(["last", "x"])?, row as f64 + 0.75);
    assert!(sample.get::<i16>("single").is_err());
    assert_eq!(sample.array("single")?.dimensions(), &[1]);
    assert_eq!(sample.array("single")?.values(), PrimitiveSlice::I16(&[-4]));
    assert_eq!(sample.array("bins")?.dimensions(), &[2, 3]);
    assert_eq!(
        sample.array("bins")?.values(),
        PrimitiveSlice::I32(&[1, 2, 3, 4, 5, 6 + row])
    );
    assert_eq!(
        sample.array("edges")?.values(),
        PrimitiveSlice::F64(&[-1.5, 0., 2.25])
    );
    assert_eq!(
        sample.array("cuts")?.values(),
        PrimitiveSlice::Bool(&[true, false, true])
    );
    Ok(())
}

#[test]
fn ordinary_numeric_members_and_arrays_in_root_objects_and_entries() -> Result<(), froot::Error> {
    let file = RootFile::from_source(
        MemorySource::new(MEASUREMENTS),
        ReadOptions::with_budget(500_000)?,
    )?;
    let sample = file.record("sample")?;
    assert_eq!(sample.array("bins")?.dimensions(), &[2, 3]);
    check_measurements(sample.record(), 3)?;
    let tree = file.tree("events")?;
    assert_eq!(tree.entries(), 7);
    for (i, row) in tree.rows()?.enumerate() {
        check_measurements(row?.record("sample")?, i as i32)?;
    }
    Ok(())
}

#[test]
fn write_conventional_scalars_arrays_and_repeated_children()
-> Result<(), Box<dyn std::error::Error>> {
    let file = RootFile::from_source(
        MemorySource::new(MEASUREMENTS),
        ReadOptions::with_budget(500_000)?,
    )?;
    let input = file.record("sample")?;
    let tree = file.tree("events")?;
    let encoders = declarations::encoders()?;
    let mut writer = froot::MultiFileWriter::new(
        std::io::Cursor::new(Vec::new()),
        froot::WriteOptions::new(500_000, 3)?,
    )
    .map_err(|e| e.error)?;
    let target = froot::EncodeTarget::objectwise(b"Measurements", 1);
    let object = writer.add_object(&writer.root(), b"sample", target, &encoders)?;
    writer.write_object(&object, input.record())?;
    let dataset = writer.add_tree(
        &writer.root(),
        b"events",
        b"sample",
        froot::TreeWriteTarget::Record {
            target,
            registry: &encoders,
        },
    )?;
    for batch in tree.batches()? {
        writer.append_records(&dataset, batch?.branch_column("sample")?.as_record()?)?;
    }
    let bytes = writer
        .finish()
        .map_err(|e| e.error)?
        .destination
        .into_inner();
    if let Some(path) = std::env::var_os("FROOT_MEASUREMENTS_OUTPUT") {
        std::fs::write(path, &bytes)?;
    }
    let copy = RootFile::from_source(MemorySource::new(bytes), ReadOptions::with_budget(500_000)?)?;
    check_measurements(copy.record("sample")?.record(), 3)?;
    let events = copy.tree("events")?;
    assert_eq!(events.entries(), 7);
    for (i, row) in events.rows()?.enumerate() {
        check_measurements(row?.record("sample")?, i as i32)?;
    }
    Ok(())
}
