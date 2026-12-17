use froot::io::{ByteSource, MemorySource};
use froot::{
    Error, ErrorKind, EventBatch, EventMapping, FieldHandle, FieldValues, FileWriter,
    MultiFileWriter, PrimitiveSlice, PrimitiveType, RNTupleFieldTarget, RNTupleInput,
    RNTupleWriteField, RNTupleWriteTarget, ReadOptions, RootFile, Shape, WriteCompression,
    WriteOptions, WriteStage, WriterInput, WriterInputMapping,
};
use std::cell::Cell;
use std::io::{self, Cursor};
use std::rc::Rc;

const DEFAULT_EDGE: bool = cfg!(feature = "default-edge");
const ZLIB: bool = cfg!(feature = "zlib") || DEFAULT_EDGE;
const PAYLOADS: &[u8] = include_bytes!("../../../codec_profiles/payloads.root");
const ROWS: u64 = 2048;

struct Codec {
    tree: &'static [u8],
    label: &'static str,
    enabled: bool,
    writer: WriteCompression,
    compressed_metadata: &'static [u8],
}

const CODECS: &[Codec] = &[
    Codec {
        tree: b"zlib",
        writer: WriteCompression::Zlib { level: 5 },
        label: "zlib",
        enabled: ZLIB,
        compressed_metadata: include_bytes!("../../../ttree_zlib/events.root"),
    },
    Codec {
        tree: b"lz4",
        writer: WriteCompression::Lz4,
        label: "LZ4",
        enabled: cfg!(feature = "lz4") || DEFAULT_EDGE,
        compressed_metadata: include_bytes!("../../../ttree_lz4/events.root"),
    },
    Codec {
        tree: b"zstd",
        writer: WriteCompression::Zstd { level: 5 },
        label: "Zstandard",
        enabled: cfg!(feature = "zstd") || DEFAULT_EDGE,
        compressed_metadata: include_bytes!("../../../ttree_zstd/events.root"),
    },
    Codec {
        tree: b"lzma",
        writer: WriteCompression::Xz { level: 7 },
        label: "XZ",
        enabled: cfg!(feature = "lzma") || DEFAULT_EDGE,
        compressed_metadata: include_bytes!("../../../ttree_xz/events.root"),
    },
];

impl Codec {
    fn assert_disabled(&self, error: &Error) {
        assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
        assert_eq!(
            error.context,
            format!("ROOT {} feature is disabled", self.label)
        );
    }
}

fn read_options() -> ReadOptions {
    ReadOptions::with_budget(2_000_000).unwrap()
}

#[test]
fn codec_availability_is_checked_when_compressed_metadata_is_opened() {
    for codec in CODECS {
        let file =
            RootFile::from_source(MemorySource::new(codec.compressed_metadata), read_options())
                .unwrap();
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        assert!(key.record_bytes() - u32::from(key.key_bytes()) < key.object_bytes());
        let result = file.open_tree(&key);
        if codec.enabled {
            assert!(result.unwrap().entries() > 0);
        } else {
            let error = result.err().unwrap();
            codec.assert_disabled(&error);
        }
    }
}

#[test]
fn codec_availability_is_checked_when_a_compressed_basket_is_read() {
    let file = RootFile::from_source(MemorySource::new(PAYLOADS), read_options()).unwrap();
    let keys = file.key_catalog();
    for codec in CODECS {
        let key = keys.key_latest(codec.tree).unwrap().unwrap();
        assert_eq!(
            key.record_bytes() - u32::from(key.key_bytes()),
            key.object_bytes()
        );
        let tree = file.open_tree(&key).unwrap();
        assert_eq!(tree.entries(), ROWS);
        let field = tree.schema().field_named(b"value").unwrap().unwrap();
        let plan = tree.prepare(&field).unwrap();
        let mut reader = plan.reader(0..ROWS, 128, 512).unwrap();
        if codec.enabled {
            let mut values = Vec::new();
            while let Some(batch) = reader.try_next_batch().unwrap() {
                values.extend_from_slice(batch.column(&field).unwrap().as_i32().unwrap());
            }
            assert_eq!(
                values,
                (0..ROWS as i32).map(|row| row % 7).collect::<Vec<_>>()
            );
        } else {
            let error = reader.try_next_batch().err().unwrap();
            codec.assert_disabled(&error);
            let context = error.read_context.unwrap();
            assert_eq!(context.dataset_key_offset, key.offset());
            assert_eq!(context.entries, Some(0..128));
            assert!(reader.try_next_batch().unwrap().is_none());
        }
    }
}

struct ApplicationSource {
    bytes: MemorySource<Vec<u8>>,
    reads: Rc<Cell<usize>>,
}

impl ByteSource for ApplicationSource {
    fn len(&self) -> u64 {
        self.bytes.len()
    }

    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
        self.bytes.read_exact_at(offset, dst)?;
        if !dst.is_empty() {
            self.reads.set(self.reads.get() + 1);
        }
        Ok(())
    }
}

struct ApplicationInput<'a>(&'a [i32]);

impl WriterInputMapping for ApplicationInput<'_> {
    fn bind(&self) -> Result<WriterInput<'_>, Error> {
        Ok(WriterInput::Scalars {
            branch: b"value",
            values: PrimitiveSlice::I32(self.0),
        })
    }
}

struct ApplicationMapping;

impl EventMapping for ApplicationMapping {
    type Binding = FieldHandle;
    type Columns<'batch> = &'batch [i32];
    type View<'batch> = &'batch i32;

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        assert_eq!(field.shape(), Some(Shape::Primitive(PrimitiveType::I32)));
        Ok(field.clone())
    }

    fn bind_batch<'batch>(
        field: &FieldHandle,
        batch: &'batch EventBatch,
    ) -> Result<Self::Columns<'batch>, Error> {
        batch.column(field)?.as_i32()
    }

    fn view<'batch>(columns: &Self::Columns<'batch>, row: usize) -> Self::View<'batch> {
        &columns[row]
    }
}

#[test]
fn manual_mappings_and_source_round_trip_the_public_writer_profiles() {
    let input: Vec<_> = (0..ROWS as i32).map(|row| row % 7).collect();
    for codec in std::iter::once(None).chain(CODECS.iter().map(Some)) {
        let compression = codec.map_or(WriteCompression::Raw, |codec| codec.writer);
        let options = WriteOptions::new(8_000_000, input.len())
            .unwrap()
            .with_compression(compression);
        let destination = Cursor::new(Vec::new());
        let writer = FileWriter::new(destination, b"events", b"value", options);
        if let Some(codec) = codec.filter(|codec| !codec.enabled) {
            let failure = writer.err().unwrap();
            codec.assert_disabled(&failure.error);
            assert!(failure.destination.into_inner().is_empty());
            continue;
        }
        let mut writer = writer.unwrap();
        writer.append_mapped(&ApplicationInput(&input)).unwrap();
        let bytes = writer.finish().unwrap().destination.into_inner();
        let reads = Rc::new(Cell::new(0));
        let source = ApplicationSource {
            bytes: MemorySource::new(bytes),
            reads: Rc::clone(&reads),
        };
        let file = RootFile::from_source(source, read_options()).unwrap();
        let keys = file.key_catalog();
        let key = keys.key_latest(b"events").unwrap().unwrap();
        assert_eq!(
            key.record_bytes() - u32::from(key.key_bytes()) < key.object_bytes(),
            codec.is_some()
        );
        let tree = file.open_tree(&key).unwrap();
        let field = tree.schema().field_named(b"value").unwrap().unwrap();
        let plan = tree.prepare(&field).unwrap();
        let mapping = plan.prepare_mapping::<ApplicationMapping>().unwrap();
        let reads_before = reads.get();
        let mut reader = plan.reader(0..ROWS, 128, 512).unwrap();
        let mut values = Vec::new();
        while let Some(batch) = reader.try_next_batch().unwrap() {
            values.extend(batch.view_as(&mapping).unwrap().rows().copied());
        }
        assert_eq!(values, input);
        assert!(reads.get() > reads_before);
    }
}

#[test]
fn a_manual_mapping_reads_a_native_rntuple_with_a_linked_attribute_set() {
    let i32_field = |name| {
        RNTupleWriteField::Native(RNTupleFieldTarget {
            name,
            primitive: PrimitiveType::I32,
            dimensions: &[],
        })
    };
    let input = (0..512).map(|entry| entry % 7 - 3).collect::<Vec<_>>();
    let compression = if ZLIB {
        WriteCompression::Zlib { level: 4 }
    } else {
        WriteCompression::Raw
    };
    let options = WriteOptions::new(2_000_000, 4)
        .unwrap()
        .with_compression(compression);
    let mut writer = MultiFileWriter::new(Cursor::new(Vec::new()), options).unwrap();
    let events = writer
        .add_rntuple(
            &writer.root(),
            b"events",
            RNTupleWriteTarget {
                fields: &[i32_field(b"id")],
                page_entries: 128,
                cluster_entries: 192,
                registry: None,
            },
        )
        .unwrap();
    writer
        .create_rntuple_attribute_set(&events, b"quality", &[i32_field(b"code")])
        .unwrap();
    writer
        .append_rntuple(
            &events,
            &[RNTupleInput::Native(FieldValues::Scalar(
                PrimitiveSlice::I32(&input),
            ))],
        )
        .unwrap();
    writer
        .append_rntuple_attribute(
            &events,
            b"quality",
            127,
            9,
            &[RNTupleInput::Native(FieldValues::Scalar(
                PrimitiveSlice::I32(&[42]),
            ))],
        )
        .unwrap();
    let written = writer.finish().unwrap();
    assert_eq!(written.progress.stage, WriteStage::Flushed);

    let reads = Rc::new(Cell::new(0));
    let source = ApplicationSource {
        bytes: MemorySource::new(written.destination.into_inner()),
        reads: Rc::clone(&reads),
    };
    let file = RootFile::from_source(source, read_options()).unwrap();
    let keys = file.key_catalog();
    assert_eq!(keys.keys().count(), 1);
    let events = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = events.schema().field_named(b"id").unwrap().unwrap();
    let prepared = events.prepare(&field).unwrap();
    let mapping = prepared.prepare_mapping::<ApplicationMapping>().unwrap();
    let mut reader = prepared.reader(0..events.entries(), 73, 292).unwrap();
    let mut values = Vec::new();
    let before = reads.get();
    for batch in reader.batches() {
        values.extend(batch.unwrap().view_as(&mapping).unwrap().rows().copied());
    }
    assert_eq!(values, input);
    assert!(reads.get() > before);
    let quality = events.open_attribute_set("quality").unwrap().unwrap();
    assert_eq!(quality.entries(), 1);
    let batch = quality
        .reader(0..1, 1, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(batch.range(0).unwrap(), 127..136);
    let values = batch.records();
    let code = values.field_named(b"code").unwrap().unwrap();
    assert_eq!(values.row(0).unwrap().i32(&code).unwrap(), 42);
}

#[cfg(feature = "default-edge")]
#[test]
fn both_dependency_edges_share_public_types() {
    let options: froot_consumer_default_edge::froot::ReadOptions = read_options();
    let file = RootFile::from_source(MemorySource::new(PAYLOADS), options).unwrap();
    assert!(file.key_catalog().key_latest(b"zlib").unwrap().is_some());
}
