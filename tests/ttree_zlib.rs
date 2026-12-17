use froot::io::MemorySource;
use froot::{ReadOptions, RootFile};

const EVENTS: &[u8] = include_bytes!("fixtures/ttree_zlib/events.root");

#[cfg(feature = "zlib")]
#[test]
fn scalar_entries_cross_root_zlib_blocks_inside_one_basket() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(20_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"value").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let range = 4_194_429..4_194_435;
    let expected: Vec<i32> = range.clone().map(|entry| (entry % 16) as i32 - 8).collect();
    let batch = plan
        .reader(range.clone(), 6, 24)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(batch.entry_range(), range);
    assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), expected);
}

#[cfg(not(feature = "zlib"))]
#[test]
fn a_compressed_key_is_discoverable_with_zlib_disabled() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let error = file
        .open_tree(&key)
        .err()
        .expect("zlib feature is disabled");
    assert_eq!(error.kind, froot::ErrorKind::Unsupported);
    assert!(error.context.contains("zlib"), "{error}");
}

#[cfg(feature = "zlib")]
mod enabled {
    use super::*;
    use froot::{
        DecoderRegistry, EncodeTarget, EncoderRegistry, ErrorKind, FileWriter, WriteCompression,
        WriteOptions, WriteStage,
    };
    use std::io::Cursor;

    fn options(limit: u64, rows: usize) -> WriteOptions {
        WriteOptions::new(limit, rows)
            .unwrap()
            .with_compression(WriteCompression::Zlib { level: 1 })
    }

    fn save(name: &str, bytes: &[u8]) {
        if let Some(directory) = std::env::var_os("FROOT_ZLIB_FIXTURE_OUTPUT") {
            std::fs::write(std::path::Path::new(&directory).join(name), bytes).unwrap();
        }
    }

    #[test]
    fn zlib_writer_emits_scalar_record_empty_and_object_profiles() {
        let source = RootFile::from_source(
            MemorySource::new(EVENTS),
            ReadOptions::with_budget(2_000_000).unwrap(),
        )
        .unwrap();
        let keys = source.key_catalog();
        let records = source
            .open_tree(&keys.key_latest(b"records").unwrap().unwrap())
            .unwrap();
        let record_plan = records
            .prepare(&records.schema().field_named(b"p4").unwrap().unwrap())
            .unwrap();
        let input = record_plan
            .reader(0..800, 800, 100_000)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap();
        let object_key = keys.key_latest(b"p4").unwrap().unwrap();
        let object_plan = source
            .prepare_object(&object_key, &DecoderRegistry::standard())
            .unwrap();
        let object = source.load_object(&object_plan).unwrap();
        let encoders = EncoderRegistry::standard();

        let mut scalar = FileWriter::new(
            Cursor::new(Vec::new()),
            b"events",
            b"value",
            options(3_000_000, 1600),
        )
        .unwrap();
        let values: Vec<i32> = (0..2000).map(|row| row % 16 - 8).collect();
        scalar.append(&values[..1]).unwrap();
        scalar.flush().unwrap();
        scalar.append(&values[1..]).unwrap();
        let scalar = scalar.finish().unwrap().destination.into_inner();
        save("scalar.root", &scalar);
        let file = RootFile::from_source(
            MemorySource::new(scalar),
            ReadOptions::with_budget(2_000_000).unwrap(),
        )
        .unwrap();
        let scalar_tree = file
            .open_tree(&file.key_catalog().key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let scalar_plan = scalar_tree
            .prepare(&scalar_tree.schema().field_named(b"value").unwrap().unwrap())
            .unwrap();
        let batch = scalar_plan
            .reader(0..2000, 2000, 8000)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap();
        assert_eq!(
            batch.column(scalar_plan.field()).unwrap().as_i32().unwrap(),
            values
        );

        let target = EncodeTarget::objectwise(b"TLorentzVector", 4);
        let parallel_fixture = std::env::var("FROOT_ZLIB_PARALLEL_FIXTURE").as_deref() == Ok("1");
        let write_options = if parallel_fixture {
            let parallel = froot::ParallelOptions::new(2, 3_000_000).unwrap();
            options(6_000_000, 800).with_parallel_compression(parallel)
        } else {
            options(3_000_000, 800)
        };
        let mut writer = FileWriter::new_record_tree(
            Cursor::new(Vec::new()),
            b"records",
            b"p4",
            target,
            &encoders,
            write_options,
        )
        .unwrap();
        writer
            .append_records(
                input
                    .column(record_plan.field())
                    .unwrap()
                    .as_record()
                    .unwrap(),
            )
            .unwrap();
        if parallel_fixture {
            let accounting = writer.accounting();
            assert!(accounting.peak_bytes >= accounting.retained_bytes + 2_000_000);
        }
        let output = writer.finish().unwrap().destination.into_inner();
        save("records.root", &output);
        let file = RootFile::from_source(
            MemorySource::new(output),
            ReadOptions::with_budget(2_000_000).unwrap(),
        )
        .unwrap();
        let tree = file
            .open_tree(&file.key_catalog().key_latest(b"records").unwrap().unwrap())
            .unwrap();
        let plan = tree
            .prepare(&tree.schema().field_named(b"p4").unwrap().unwrap())
            .unwrap();
        let batch = plan
            .reader(795..800, 5, 1024)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap();
        let records = batch.column(plan.field()).unwrap().as_record().unwrap();
        assert_eq!(
            records
                .column(&records.field_named(b"fE").unwrap().unwrap())
                .unwrap()
                .as_f64()
                .unwrap(),
            [-4.; 5]
        );

        let empty = FileWriter::new(
            Cursor::new(Vec::new()),
            b"empty",
            b"value",
            options(3_000_000, 10),
        )
        .unwrap()
        .finish()
        .unwrap()
        .destination
        .into_inner();
        save("empty.root", &empty);
        let file = RootFile::from_source(
            MemorySource::new(empty),
            ReadOptions::with_budget(2_000_000).unwrap(),
        )
        .unwrap();
        let tree = file
            .open_tree(&file.key_catalog().key_latest(b"empty").unwrap().unwrap())
            .unwrap();
        let plan = tree
            .prepare(&tree.schema().field_named(b"value").unwrap().unwrap())
            .unwrap();
        assert!(
            plan.reader(0..0, 1, 4)
                .unwrap()
                .try_next_batch()
                .unwrap()
                .is_none()
        );

        let mut object_writer = FileWriter::new_object(
            Cursor::new(Vec::new()),
            b"p4",
            target,
            &encoders,
            options(3_000_000, 1),
        )
        .unwrap();
        object_writer.write_object(object.record()).unwrap();
        let output = object_writer.finish().unwrap().destination.into_inner();
        save("object.root", &output);
        let file = RootFile::from_source(
            MemorySource::new(output),
            ReadOptions::with_budget(2_000_000).unwrap(),
        )
        .unwrap();
        let keys = file.key_catalog();
        let plan = file
            .prepare_object(
                &keys.key_latest(b"p4").unwrap().unwrap(),
                &DecoderRegistry::standard(),
            )
            .unwrap();
        let object = file.load_object(&plan).unwrap();
        let value = object.record();
        assert_eq!(
            value
                .f64(&value.field_named(b"fE").unwrap().unwrap())
                .unwrap(),
            -4.
        );
    }

    #[test]
    fn insufficient_zlib_workspace_preserves_reader_progress_and_writer_destination() {
        let source = RootFile::from_source(
            MemorySource::new(EVENTS),
            ReadOptions::with_budget(500_000).unwrap(),
        )
        .unwrap();
        let keys = source.key_catalog();
        let tree = source
            .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let field = tree.schema().field_named(b"value").unwrap().unwrap();
        let plan = tree.prepare(&field).unwrap();
        let mut reader = plan.reader(0..4, 4, 16).unwrap();
        let budget = source.memory_budget();
        let baseline = budget.snapshot().retained_bytes;
        budget.set_limit(baseline + 100_000).unwrap();
        let error = reader.try_next_batch().err().unwrap();
        assert_eq!(error.kind, ErrorKind::ResourceLimit);
        assert_eq!(error.context, "ROOT zlib decoder workspace");
        assert_eq!(budget.snapshot().retained_bytes, baseline);
        budget.set_limit(500_000).unwrap();
        let batch = reader.try_next_batch().unwrap().unwrap();
        assert_eq!(batch.entry_range(), 0..4);
        assert_eq!(
            batch.column(&field).unwrap().as_i32().unwrap(),
            [-8, -7, -6, -5]
        );

        let failure = FileWriter::new(
            Cursor::new(Vec::new()),
            b"events",
            b"value",
            options(700_000, 20),
        )
        .err()
        .expect("encoder workspace must be admitted before bootstrap");
        assert_eq!(failure.error.kind, ErrorKind::ResourceLimit);
        assert_eq!(failure.error.context, "ROOT zlib encoder workspace");
        assert_eq!(failure.progress.stage, WriteStage::Untouched);
        assert!(failure.destination.into_inner().is_empty());

        let mut writer = FileWriter::new(
            Cursor::new(Vec::new()),
            b"events",
            b"value",
            options(3_000_000, 100),
        )
        .unwrap();
        let budget = writer.memory_budget();
        let baseline = budget.snapshot().retained_bytes;
        budget.set_limit(baseline + 100).unwrap();
        assert_eq!(
            writer.append(&[2; 100]).unwrap_err().kind,
            ErrorKind::ResourceLimit
        );
        assert_eq!(writer.entries(), 0);
        assert_eq!(budget.snapshot().retained_bytes, baseline);
        budget.set_limit(3_000_000).unwrap();
        writer.append(&[2; 100]).unwrap();
        assert_eq!(writer.finish().unwrap().entries, 100);
    }

    #[test]
    fn append_admits_known_zlib_finish_growth_before_accepting_rows() {
        let mut writer = FileWriter::new(
            Cursor::new(Vec::new()),
            b"events",
            b"value",
            options(3_000_000, 1),
        )
        .unwrap();
        let budget = writer.memory_budget();
        let baseline = budget.snapshot().retained_bytes;
        budget.set_limit(baseline + 26_000).unwrap();
        let failure = writer.append(&[7; 1000]).unwrap_err();
        assert_eq!(failure.kind, ErrorKind::ResourceLimit);
        assert_eq!(failure.context, "compression output staging");
        assert_eq!(writer.entries(), 0);
        assert_eq!(budget.snapshot().retained_bytes, baseline);

        budget.set_limit(3_000_000).unwrap();
        writer.append(&[7; 1000]).unwrap();
        budget.set_limit(budget.snapshot().retained_bytes).unwrap();
        assert_eq!(writer.finish().unwrap().entries, 1000);
    }

    #[test]
    fn opens_preexisting_compressed_tree_with_user_info() {
        let file = RootFile::from_source(
            MemorySource::new(EVENTS),
            ReadOptions::with_budget(500_000).unwrap(),
        )
        .unwrap();
        let keys = file.key_catalog();
        let key = keys.key_latest(b"auxiliary").unwrap().unwrap();
        assert!(key.object_bytes() > key.record_bytes() - u32::from(key.key_bytes()));
        let tree = file.open_tree(&key).unwrap();
        let info = tree.load_user_info().unwrap().unwrap();
        assert_eq!(info.len(), 1);
        let froot::ObjectAvailability::Available(value) = info.entry(0).unwrap().object() else {
            panic!("fixture TNamed is unavailable");
        };
        let record = value.record();
        let name = record.field_named(b"fName").unwrap().unwrap();
        assert_eq!(record.bytes(&name).unwrap(), b"example");
    }

    #[test]
    fn corruption_in_a_later_basket_releases_unpublished_data() {
        // Method, stored size, decoded size, and final Adler byte from the pinned block inventory.
        for (at, replacement, failure_offset) in [
            (431, Some(7), 429),
            (434, Some(0xff), 429),
            (436, Some(0xfe), 355),
            (114402, None, 114362),
        ] {
            let mut bytes = EVENTS.to_vec();
            bytes[at] = replacement.unwrap_or(bytes[at] ^ 1);
            let source = RootFile::from_source(
                MemorySource::new(bytes),
                ReadOptions::with_budget(20_000_000).unwrap(),
            )
            .unwrap();
            let keys = source.key_catalog();
            let tree = source
                .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
                .unwrap();
            let field = tree.schema().field_named(b"value").unwrap().unwrap();
            let mut reader = tree
                .prepare(&field)
                .unwrap()
                .reader(126..132, 2, 8)
                .unwrap();
            let first = reader.try_next_batch().unwrap().unwrap();
            let baseline = source.accounting().retained_bytes;
            let error = reader.try_next_batch().err().unwrap();
            assert_eq!(
                error.kind,
                ErrorKind::Malformed,
                "mutation at {at}: {error}"
            );
            assert_eq!(error.offset, failure_offset, "mutation at {at}: {error}");
            assert_eq!(error.read_context.unwrap().entries, Some(128..130));
            assert_eq!(source.accounting().retained_bytes, baseline);
            assert!(reader.try_next_batch().unwrap().is_none());
            assert_eq!(first.column(&field).unwrap().as_i32().unwrap(), [6, 7]);
        }
    }
}

#[cfg(not(feature = "zlib"))]
#[test]
fn disabled_zlib_writer_leaves_the_destination_untouched() {
    use froot::{ErrorKind, FileWriter, WriteCompression, WriteOptions, WriteStage};
    use std::io::Cursor;
    let options = WriteOptions::new(3_000_000, 4)
        .unwrap()
        .with_compression(WriteCompression::Zlib { level: 1 });
    let failure = FileWriter::new(Cursor::new(Vec::new()), b"events", b"value", options)
        .err()
        .expect("zlib output requires the feature");
    assert_eq!(failure.error.kind, ErrorKind::Unsupported);
    assert_eq!(failure.progress.stage, WriteStage::Untouched);
    assert!(failure.destination.into_inner().is_empty());
}
