use froot::{
    DecoderRegistry, EncoderRegistry, ErrorKind, FieldValues, KeyCopyOptions, KeyCycle,
    MultiFileWriter, PrimitiveSlice, PrimitiveType, RNTupleFieldTarget, RNTupleInput,
    RNTupleWriteField, RNTupleWriteTarget, ReadOptions, RootFile, WriteOptions, io::ByteSource,
};
use std::{
    fs::File,
    io::{self, Seek, SeekFrom, Write},
};

const PREFIX: &[u8] = include_bytes!("fixtures/ttree_large/source-prefix.bin");
const SUFFIX: &[u8] = include_bytes!("fixtures/ttree_large/source-suffix.bin");
const SUFFIX_OFFSET: u64 = (1 << 32) + 4096;
const LATE_BASKET: u64 = 4_294_971_605; // Recorded by the independent ROOT oracle.

struct SparseSource<'a> {
    suffix: &'a [u8],
    truncate_basket: bool,
}

impl ByteSource for SparseSource<'_> {
    fn len(&self) -> u64 {
        SUFFIX_OFFSET + self.suffix.len() as u64
    }

    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
        let end = offset
            .checked_add(dst.len() as u64)
            .filter(|&end| end <= self.len())
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        if self.truncate_basket && offset == LATE_BASKET {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        dst.fill(0);
        for (start, bytes) in [(0, PREFIX), (SUFFIX_OFFSET, self.suffix)] {
            let lo = offset.max(start);
            let hi = end.min(start + bytes.len() as u64);
            if lo < hi {
                dst[(lo - offset) as usize..(hi - offset) as usize]
                    .copy_from_slice(&bytes[(lo - start) as usize..(hi - start) as usize]);
            }
        }
        Ok(())
    }
}

fn options() -> ReadOptions {
    ReadOptions::with_budget(1_000_000).unwrap()
}

#[test]
fn reads_mixed_root_keys_and_baskets_above_four_gib() {
    let source = SparseSource {
        suffix: SUFFIX,
        truncate_basket: false,
    };
    check_source(&RootFile::from_source(source, options()).unwrap());
    if let Some(path) = std::env::var_os("FROOT_LARGE_SOURCE") {
        check_source(&RootFile::open(path, options()).unwrap());
    }
}

fn check_source<S: ByteSource>(file: &RootFile<S>) {
    assert_eq!(file.version(), 1_064_004);
    let root = file.root_directory();
    let early = root.key_latest(b"early").unwrap().unwrap();
    let events = root.key_latest(b"events").unwrap().unwrap();
    assert_eq!(early.key_version(), 4);
    assert_eq!(events.key_version(), 1004);
    assert!(events.offset() > u64::from(u32::MAX));
    let tree = file.open_tree(&events).unwrap();
    let field = tree.schema().field_named(b"value").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..2, 2, 128).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(
        batch.column(plan.field()).unwrap().as_i32().unwrap(),
        [7, -11]
    );
    assert!(reader.try_next_batch().unwrap().is_none());
    for (name, payload, version) in [
        (b"before".as_slice(), b"low child".as_slice(), 4),
        (b"after", b"late child", 1004),
    ] {
        let dir = root
            .open_directory(&root.key_latest(name).unwrap().unwrap())
            .unwrap();
        let key = dir.key_latest(b"child").unwrap().unwrap();
        assert_eq!(key.key_version(), version);
        let plan = dir
            .prepare_object(&key, &DecoderRegistry::standard())
            .unwrap();
        let named = dir.load_object(&plan).unwrap();
        let record = named.record();
        let field = record.field_named(b"fName").unwrap().unwrap();
        assert_eq!(record.bytes(&field).unwrap(), payload);
    }
}

#[test]
fn overflowed_wide_key_extent_is_rejected_at_the_directory_index() {
    let source = SparseSource {
        suffix: SUFFIX,
        truncate_basket: false,
    };
    let file = RootFile::from_source(source, options()).unwrap();
    let root = file.root_directory();
    let events = root.key_latest(b"events").unwrap().unwrap();
    let raw = events.raw_header();
    let at = SUFFIX
        .windows(raw.len())
        .rposition(|bytes| bytes == raw)
        .unwrap();
    assert!(SUFFIX_OFFSET + at as u64 > events.offset());
    let mut suffix = SUFFIX.to_vec();
    suffix[at + 18..at + 26].copy_from_slice(&u64::MAX.to_be_bytes());
    let source = SparseSource {
        suffix: &suffix,
        truncate_basket: false,
    };
    let Err(error) = RootFile::from_source(source, options()) else {
        panic!("overflowing key extent was accepted");
    };
    assert_eq!(error.kind, ErrorKind::Malformed);
    assert_eq!(error.context, "key record outside directory or file extent");
    assert!(error.offset > u64::from(u32::MAX));
}

#[test]
fn truncated_wide_basket_reports_its_physical_position_and_tree() {
    let source = SparseSource {
        suffix: SUFFIX,
        truncate_basket: true,
    };
    let file = RootFile::from_source(source, options()).unwrap();
    let root = file.root_directory();
    let events = root.key_latest(b"events").unwrap().unwrap();
    let tree = file.open_tree(&events).unwrap();
    let field = tree.schema().field_named(b"value").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan.reader(0..2, 1, 128).unwrap();
    let early = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(early.column(plan.field()).unwrap().as_i32().unwrap(), [7]);
    let Err(error) = reader.try_next_batch() else {
        panic!("truncated basket was accepted");
    };
    assert_eq!(error.kind, ErrorKind::Io);
    assert_eq!(error.offset, LATE_BASKET);
    assert_eq!(
        error.read_context.unwrap().dataset_key_offset,
        events.offset()
    );
}

struct SparseDestination<'a> {
    file: File,
    padding: &'a [u8],
}

impl Write for SparseDestination<'_> {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        if input == self.padding {
            self.file.seek(SeekFrom::Current(input.len() as i64))?;
            Ok(input.len())
        } else {
            self.file.write(input)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for SparseDestination<'_> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.file.seek(from)
    }
}

#[test]
fn writes_mixed_root_keys_and_baskets_above_four_gib() {
    let (Some(source), Some(padding), Some(output)) = (
        std::env::var_os("FROOT_LARGE_SOURCE"),
        std::env::var_os("FROOT_LARGE_PADDING"),
        std::env::var_os("FROOT_LARGE_OUTPUT"),
    ) else {
        return;
    };
    let source = RootFile::open(source, ReadOptions::with_budget(1_000_000).unwrap()).unwrap();
    let padding_file =
        RootFile::open(padding, ReadOptions::with_budget(64_000_000).unwrap()).unwrap();
    let decoder = DecoderRegistry::standard();
    let encoder = EncoderRegistry::standard();
    let padding_keys = padding_file.key_catalog();
    let padding_key = padding_keys.key_latest(b"padding").unwrap().unwrap();
    let padding_plan = padding_file.prepare_object(&padding_key, &decoder).unwrap();
    let padding = padding_file.load_object(&padding_plan).unwrap();
    let value = padding.record();
    let field = value.field_named(b"fString").unwrap().unwrap();
    let zeros = value.bytes(&field).unwrap();
    assert_eq!(zeros.len(), 8 * 1024 * 1024);
    assert!(zeros.iter().all(|&byte| byte == 0));
    let destination = SparseDestination {
        file: File::create(&output).unwrap(),
        padding: zeros,
    };
    let mut writer =
        MultiFileWriter::new(destination, WriteOptions::new(1_000_000, 1).unwrap()).unwrap();
    let root = writer.root();
    let input = source.root_directory();
    let early_key = input.key_latest(b"early").unwrap().unwrap();
    let early = input
        .load_object(&input.prepare_object(&early_key, &decoder).unwrap())
        .unwrap();
    writer
        .copy_object(&root, &early_key, &early, Default::default(), &encoder)
        .unwrap();
    let events = writer
        .add_scalar_tree(&root, b"events", b"value", PrimitiveType::I32)
        .unwrap();
    let fields = [RNTupleWriteField::Native(RNTupleFieldTarget {
        name: b"value",
        primitive: PrimitiveType::I32,
        dimensions: &[],
    })];
    let modern = writer
        .add_rntuple(
            &root,
            b"modern",
            RNTupleWriteTarget {
                fields: &fields,
                page_entries: 1,
                cluster_entries: 1,
                registry: None,
            },
        )
        .unwrap();
    for (name, value) in [(b"before".as_slice(), 7), (b"after", -11)] {
        let input_dir = input
            .open_directory(&input.key_latest(name).unwrap().unwrap())
            .unwrap();
        let key = input_dir.key_latest(b"child").unwrap().unwrap();
        let child = input_dir
            .load_object(&input_dir.prepare_object(&key, &decoder).unwrap())
            .unwrap();
        let output_dir = writer.add_directory(&root, name).unwrap();
        writer
            .copy_object(&output_dir, &key, &child, Default::default(), &encoder)
            .unwrap();
        writer
            .append_scalars(&events, PrimitiveSlice::I32(&[value]))
            .unwrap();
        writer
            .append_rntuple(
                &modern,
                &[RNTupleInput::Native(FieldValues::Scalar(
                    PrimitiveSlice::I32(&[2 * value]),
                ))],
            )
            .unwrap();
        if name == b"before" {
            for _ in 0..513 {
                writer
                    .copy_object(
                        &root,
                        &padding_key,
                        &padding,
                        KeyCopyOptions {
                            cycle: Some(KeyCycle::Next),
                            ..Default::default()
                        },
                        &encoder,
                    )
                    .unwrap();
            }
        }
    }
    let finished = writer.finish().unwrap();
    assert_eq!(finished.file_version, 1_064_004);
    assert!(finished.extent > u64::from(u32::MAX));
    assert_eq!(
        finished.destination.file.metadata().unwrap().len(),
        finished.extent
    );
    let file = RootFile::open(output, ReadOptions::with_budget(1_000_000).unwrap()).unwrap();
    let root = file.root_directory();
    assert_eq!(
        root.key_exact(b"padding", 1)
            .unwrap()
            .unwrap()
            .key_version(),
        4
    );
    assert_eq!(
        root.key_latest(b"padding").unwrap().unwrap().key_version(),
        1004
    );
    let tree = file
        .open_tree(&root.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let value = tree.schema().field_named(b"value").unwrap().unwrap();
    let plan = tree.prepare(&value).unwrap();
    let mut reader = plan.reader(0..2, 2, 128).unwrap();
    let events = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(
        events.column(plan.field()).unwrap().as_i32().unwrap(),
        [7, -11]
    );
    let key = root.key_latest(b"modern").unwrap().unwrap();
    assert_eq!(key.key_version(), 1004);
    let ntuple = root.open_rntuple(&key).unwrap();
    assert!(ntuple.header().offset < SUFFIX_OFFSET);
    assert!(ntuple.footer().offset > SUFFIX_OFFSET);
    assert!(ntuple.cluster_groups()[0].page_list.offset < SUFFIX_OFFSET);
    assert!(ntuple.cluster_groups()[1].page_list.offset > SUFFIX_OFFSET);
    let value = ntuple.schema().field_named(b"value").unwrap().unwrap();
    let plan = ntuple.prepare(&value).unwrap();
    let batch = plan
        .reader(0..2, 2, 8)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(batch.column(&value).unwrap().as_i32().unwrap(), [14, -22]);
}
