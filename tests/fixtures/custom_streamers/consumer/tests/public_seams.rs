use froot::io::MemorySource;
use froot::{
    DecoderRegistry, EncodeTarget, EncoderRegistry, ErrorKind, FileWriter, RNTupleInput,
    RNTupleWriteField, RNTupleWriteOptions, RNTupleWriter, ReadOptions, RecordView,
    RegistrationPolicy, RootFile, WriteOptions,
};
use froot_custom_streamer_consumer::{Codec, NAME, register_decoder, register_encoder};
use std::io::Cursor;

const PRODUCERS: [&[u8]; 2] = [
    include_bytes!("../../version-1.root"),
    include_bytes!("../../version-2.root"),
];
const BUDGET: u64 = 500_000;

fn check_value(value: RecordView<'_>, row: i32) {
    let field = |name: &[u8]| value.field_named(name).unwrap().unwrap();
    assert_eq!(value.i32(&field(b"id")).unwrap(), row * 13 - 37);
    let energy = if row == 3 {
        -0.0
    } else {
        f64::from(row) + 0.125
    };
    assert_eq!(
        value.f64(&field(b"energy")).unwrap().to_bits(),
        energy.to_bits()
    );
    let base = value.record(&field(b"TObject")).unwrap();
    assert_eq!(
        base.u32(&base.field_named(b"fUniqueID").unwrap().unwrap())
            .unwrap(),
        700 + row as u32
    );
    assert_eq!(
        base.u32(&base.field_named(b"fBits").unwrap().unwrap())
            .unwrap(),
        1 << 9
    );
    let momentum = value.record(&field(b"momentum")).unwrap();
    for (name, expected) in [
        (b"fX", f64::from(row) + 0.25),
        (b"fY", -f64::from(row) - 0.5),
        (b"fZ", 100. + f64::from(row)),
    ] {
        assert_eq!(
            momentum
                .f64(&momentum.field_named(name).unwrap().unwrap())
                .unwrap(),
            expected
        );
    }
}

#[test]
fn exact_version_plans_keep_provenance_and_survive_registry_override() {
    for (i, bytes) in PRODUCERS.into_iter().enumerate() {
        let version = i as u16 + 1;
        let file = RootFile::from_source(
            MemorySource::new(bytes),
            ReadOptions::with_budget(BUDGET).unwrap(),
        )
        .unwrap();
        let keys = file.key_catalog();
        let key = keys.key_latest(b"record").unwrap().unwrap();
        let mut registry = DecoderRegistry::standard();
        let other = Codec::default();
        register_decoder(
            &mut registry,
            3 - version,
            other.clone(),
            RegistrationPolicy::RejectConflict,
        )
        .unwrap();
        assert!(registry.requires_registration(NAME));
        let error = file.prepare_object(&key, &registry).err().unwrap();
        assert_eq!(error.kind, ErrorKind::Unsupported);
        assert_eq!(
            error.object_context().unwrap().source.version,
            Some(version)
        );
        assert_eq!(other.calls.get(), 0);

        let original = Codec::default();
        let replacement = Codec::default();
        register_decoder(
            &mut registry,
            version,
            original.clone(),
            RegistrationPolicy::RejectConflict,
        )
        .unwrap();
        let plan = file.prepare_object(&key, &registry).unwrap();
        assert_eq!(plan.source_class().checksum(), Some(564_890_707));
        assert_eq!(
            plan.catalog()
                .resolve(b"TVector3", Some(3))
                .unwrap()
                .version(),
            3
        );
        assert!(
            register_decoder(
                &mut registry,
                version,
                replacement.clone(),
                RegistrationPolicy::RejectConflict
            )
            .is_err()
        );
        register_decoder(
            &mut registry,
            version,
            replacement.clone(),
            RegistrationPolicy::Replace,
        )
        .unwrap();
        check_value(file.load_object(&plan).unwrap().record(), 3);
        assert_eq!(original.calls.get(), 1);
        assert_eq!(replacement.calls.get(), 0);

        let tree = file
            .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let field = tree.schema().field_named(b"record").unwrap().unwrap();
        let events = tree.prepare_with_registry(&field, &registry).unwrap();
        drop(registry);
        let mut reader = events.reader(0..7, 2, 10_000).unwrap();
        for batch in reader.batches() {
            let batch = batch.unwrap();
            let columns = batch.column(events.field()).unwrap().as_record().unwrap();
            for row in 0..batch.len() {
                check_value(
                    columns.row(row).unwrap(),
                    batch.entry_at(row).unwrap() as i32,
                );
            }
        }
        assert_eq!(replacement.calls.get(), 7);
    }
}

#[test]
fn changed_child_version_stops_decoding_after_the_selected_codec() {
    let mut bytes = PRODUCERS[1].to_vec();
    let pristine = RootFile::from_source(
        MemorySource::new(PRODUCERS[1]),
        ReadOptions::with_budget(BUDGET).unwrap(),
    )
    .unwrap();
    let keys = pristine.key_catalog();
    let key = keys.key_latest(b"record").unwrap().unwrap();
    // Version 2 stores the counted momentum frame just after the TObject base.
    let child_version = key.offset() as usize + key.key_bytes() as usize + 6 + 10 + 4;
    assert_eq!(&bytes[child_version..child_version + 2], &[0, 3]);
    bytes[child_version + 1] = 2;
    let file = RootFile::from_source(
        MemorySource::new(bytes.as_slice()),
        ReadOptions::with_budget(BUDGET).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"record").unwrap().unwrap();
    let mut registry = DecoderRegistry::standard();
    let alternative = Codec::default();
    register_decoder(
        &mut registry,
        1,
        alternative.clone(),
        RegistrationPolicy::RejectConflict,
    )
    .unwrap();
    register_decoder(
        &mut registry,
        2,
        Codec::default(),
        RegistrationPolicy::RejectConflict,
    )
    .unwrap();
    let plan = file.prepare_object(&key, &registry).unwrap();
    let error = file.load_object(&plan).err().unwrap();
    let child = error.object_context().unwrap();
    assert_eq!(child.source.name(), b"TVector3");
    assert_eq!(child.observed_version, Some(2));
    assert_eq!(alternative.calls.get(), 0);
}

#[test]
fn external_encoder_targets_a_different_registered_version() {
    let source = RootFile::from_source(
        MemorySource::new(PRODUCERS[0]),
        ReadOptions::with_budget(BUDGET).unwrap(),
    )
    .unwrap();
    let keys = source.key_catalog();
    let key = keys.key_latest(b"record").unwrap().unwrap();
    let mut readers = DecoderRegistry::standard();
    register_decoder(
        &mut readers,
        1,
        Codec::default(),
        RegistrationPolicy::RejectConflict,
    )
    .unwrap();
    register_decoder(
        &mut readers,
        2,
        Codec::default(),
        RegistrationPolicy::RejectConflict,
    )
    .unwrap();
    let plan = source.prepare_object(&key, &readers).unwrap();
    let value = source.load_object(&plan).unwrap();
    let mut writers = EncoderRegistry::standard();
    let original = Codec::default();
    let replacement = Codec::default();
    register_encoder(
        &mut writers,
        2,
        original.clone(),
        RegistrationPolicy::RejectConflict,
    )
    .unwrap();
    let mut writer = FileWriter::new_object(
        Cursor::new(Vec::new()),
        b"record",
        EncodeTarget::objectwise(NAME, 2),
        &writers,
        WriteOptions::new(BUDGET, 3).unwrap(),
    )
    .map_err(|failure| failure.error)
    .unwrap();
    register_encoder(
        &mut writers,
        2,
        replacement.clone(),
        RegistrationPolicy::Replace,
    )
    .unwrap();
    drop(writers);
    writer.write_object(value.record()).unwrap();
    let output = writer
        .finish()
        .map_err(|failure| failure.error)
        .unwrap()
        .destination
        .into_inner();
    assert_eq!(original.calls.get(), 1);
    assert_eq!(replacement.calls.get(), 0);
    let written = RootFile::from_source(
        MemorySource::new(output.as_slice()),
        ReadOptions::with_budget(BUDGET).unwrap(),
    )
    .unwrap();
    let keys = written.key_catalog();
    let key = keys.key_latest(b"record").unwrap().unwrap();
    let plan = written.prepare_object(&key, &readers).unwrap();
    assert_eq!(plan.source_class().version(), 2);
    check_value(written.load_object(&plan).unwrap().record(), 3);
}

#[test]
fn external_rntuple_streamers_transcode_to_a_registered_version() {
    const SOURCE: &[u8] = include_bytes!("../../../rntuple_custom_streamers/version-1.root");
    let source = RootFile::from_source(
        MemorySource::new(SOURCE),
        ReadOptions::with_budget(BUDGET).unwrap(),
    )
    .unwrap();
    let key = source.key_catalog();
    let mut decoders = DecoderRegistry::standard();
    let first = Codec::default();
    let second = Codec::default();
    for (version, codec) in [(1, &first), (2, &second)] {
        register_decoder(
            &mut decoders,
            version,
            codec.clone(),
            RegistrationPolicy::RejectConflict,
        )
        .unwrap();
    }
    let events = source
        .open_rntuple_with_registry(&key.key_latest(b"events").unwrap().unwrap(), &decoders)
        .unwrap();
    let field = events.schema().field_named(b"record").unwrap().unwrap();
    let plan = events.prepare(&field).unwrap();

    let mut encoders = EncoderRegistry::standard();
    let encoder = Codec::default();
    register_encoder(
        &mut encoders,
        2,
        encoder.clone(),
        RegistrationPolicy::RejectConflict,
    )
    .unwrap();
    let mut writer = RNTupleWriter::new_fields_with_registry(
        Cursor::new(Vec::new()),
        b"events",
        &[RNTupleWriteField::CustomStreamed {
            name: b"record",
            target: EncodeTarget::objectwise(NAME, 2),
        }],
        &encoders,
        RNTupleWriteOptions::new(BUDGET, 2, 3).unwrap(),
    )
    .unwrap();
    drop(encoders);
    for batch in plan.reader(0..7, 3, 8192).unwrap().batches() {
        let batch = batch.unwrap();
        assert_eq!(batch.source_class().unwrap().version(), 1);
        let records = batch.column(&field).unwrap().as_record().unwrap();
        writer
            .append_columns(&[RNTupleInput::Streamed(records)])
            .unwrap();
    }
    let output = writer.finish().unwrap().destination.into_inner();
    assert_eq!(first.calls.get(), 7);
    assert_eq!(encoder.calls.get(), 7);
    assert_eq!(second.calls.get(), 0);

    let written = RootFile::from_source(
        MemorySource::new(output),
        ReadOptions::with_budget(BUDGET).unwrap(),
    )
    .unwrap();
    let keys = written.key_catalog();
    let events = written
        .open_rntuple_with_registry(&keys.key_latest(b"events").unwrap().unwrap(), &decoders)
        .unwrap();
    assert_eq!(events.entries(), 7);
    let field = events.schema().field_named(b"record").unwrap().unwrap();
    let plan = events.prepare(&field).unwrap();
    for batch in plan.reader(0..events.entries(), 4, 8192).unwrap().batches() {
        let batch = batch.unwrap();
        let class = batch.source_class().unwrap();
        assert_eq!(
            (class.name(), class.version(), class.checksum()),
            (NAME, 2, Some(564_890_707))
        );
        let records = batch.column(&field).unwrap().as_record().unwrap();
        for (row, entry) in batch.entry_range().enumerate() {
            check_value(records.row(row).unwrap(), entry as i32);
        }
    }
    assert_eq!(second.calls.get(), 7);
}

#[test]
fn external_workspace_is_admitted_after_the_output_buffer() {
    let file = RootFile::from_source(
        MemorySource::new(PRODUCERS[0]),
        ReadOptions::with_budget(BUDGET).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"record").unwrap().unwrap();
    let mut readers = DecoderRegistry::standard();
    register_decoder(
        &mut readers,
        1,
        Codec::default(),
        RegistrationPolicy::RejectConflict,
    )
    .unwrap();
    let value = file
        .load_object(&file.prepare_object(&key, &readers).unwrap())
        .unwrap();
    let mut writers = EncoderRegistry::standard();
    let codec = Codec::default();
    register_encoder(
        &mut writers,
        1,
        codec.clone(),
        RegistrationPolicy::RejectConflict,
    )
    .unwrap();
    let mut writer = FileWriter::new_object(
        Cursor::new(Vec::new()),
        b"record",
        EncodeTarget::objectwise(NAME, 1),
        &writers,
        WriteOptions::new(BUDGET, 3).unwrap(),
    )
    .map_err(|failure| failure.error)
    .unwrap();
    let max_output = writer.encoder().unwrap().encoded_capacity() as u64;
    let budget = writer.memory_budget();
    budget
        .set_limit(budget.snapshot().retained_bytes + max_output + 3)
        .unwrap();
    let refusal = writer.write_object(value.record()).unwrap_err();
    assert_eq!(refusal.kind, ErrorKind::ResourceLimit);
    assert_eq!(refusal.encode_context().unwrap().target.version(), 1);
    assert_eq!(codec.calls.get(), 1);
    let aborted = writer.abort().err().expect("codec failure is terminal");
    assert_eq!(aborted.progress.accepted_entries, 0);
}

struct WrongChildVersion;
impl froot::EncoderFactory for WrongChildVersion {
    fn prepare(
        &self,
        request: &froot::EncodeRequest<'_>,
    ) -> Result<froot::PreparedEncoder, froot::Error> {
        request.prepare_child(b"TVector3", 2)
    }
}

#[test]
fn undeclared_child_version_fails_before_bootstrap() {
    let mut registry = EncoderRegistry::standard();
    register_encoder(
        &mut registry,
        2,
        Codec::default(),
        RegistrationPolicy::RejectConflict,
    )
    .unwrap();
    registry
        .register(
            NAME,
            2,
            std::rc::Rc::new(WrongChildVersion),
            RegistrationPolicy::Replace,
        )
        .unwrap();
    let failure = FileWriter::new_object(
        Cursor::new(Vec::new()),
        b"record",
        EncodeTarget::objectwise(NAME, 2),
        &registry,
        WriteOptions::new(BUDGET, 3).unwrap(),
    )
    .err()
    .unwrap();
    assert_eq!(failure.error.kind, ErrorKind::InvalidRequest);
    assert!(failure.destination.into_inner().is_empty());
}

#[test]
fn conflicting_base_checksum_fails_before_bootstrap() {
    use froot::{ClassDeclaration, MemberDeclaration, ObjectMemberVersion, PrimitiveType};
    static WRONG: ClassDeclaration = ClassDeclaration::new(
        NAME,
        2,
        564_890_707,
        &[
            MemberDeclaration::base(b"TObject", b"Basic ROOT object", 1, 0, 16),
            MemberDeclaration::scalar(b"id", b"", PrimitiveType::I32),
            MemberDeclaration::scalar(b"energy", b"", PrimitiveType::F64),
            MemberDeclaration::object(b"momentum", b"", b"TVector3", 40),
        ],
    );
    let mut registry = EncoderRegistry::standard();
    registry
        .register_declared(
            &WRONG,
            &[ObjectMemberVersion {
                member: b"momentum",
                version: 3,
            }],
            std::rc::Rc::new(Codec::default()),
            RegistrationPolicy::RejectConflict,
        )
        .unwrap();
    let failure = FileWriter::new_object(
        Cursor::new(Vec::new()),
        b"record",
        EncodeTarget::objectwise(NAME, 2),
        &registry,
        WriteOptions::new(BUDGET, 3).unwrap(),
    )
    .err()
    .unwrap();
    assert_eq!(failure.error.kind, ErrorKind::InvalidRequest);
    assert!(failure.destination.into_inner().is_empty());
}
