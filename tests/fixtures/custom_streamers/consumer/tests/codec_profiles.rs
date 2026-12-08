use froot::io::{ByteSource, MemorySource};
use froot::{
    Error, ErrorKind, EventBatch, EventMapping, FieldHandle, FileWriter, PrimitiveSlice,
    PrimitiveType, ReadOptions, RootFile, Shape, WriteCompression, WriteOptions, WriterInput,
    WriterInputMapping,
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
    compressed_metadata: &'static [u8],
}

const CODECS: &[Codec] = &[
    Codec {
        tree: b"zlib",
        label: "zlib",
        enabled: ZLIB,
        compressed_metadata: include_bytes!("../../../ttree_zlib/events.root"),
    },
    Codec {
        tree: b"lz4",
        label: "LZ4",
        enabled: cfg!(feature = "lz4") || DEFAULT_EDGE,
        compressed_metadata: include_bytes!("../../../ttree_lz4/events.root"),
    },
    Codec {
        tree: b"zstd",
        label: "Zstandard",
        enabled: cfg!(feature = "zstd") || DEFAULT_EDGE,
        compressed_metadata: include_bytes!("../../../ttree_zstd/events.root"),
    },
    Codec {
        tree: b"lzma",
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
    for compression in [WriteCompression::Raw, WriteCompression::Zlib { level: 5 }] {
        let options = WriteOptions::new(2_000_000, input.len())
            .unwrap()
            .with_compression(compression);
        let destination = Cursor::new(Vec::new());
        let writer = FileWriter::new(destination, b"events", b"value", options);
        let compressed = match compression {
            WriteCompression::Raw => false,
            WriteCompression::Zlib { .. } => true,
        };
        if compressed && !ZLIB {
            let failure = writer.err().unwrap();
            CODECS[0].assert_disabled(&failure.error);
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
            compressed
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

#[cfg(feature = "default-edge")]
#[test]
fn both_dependency_edges_share_public_types() {
    let options: froot_consumer_default_edge::froot::ReadOptions = read_options();
    let file = RootFile::from_source(MemorySource::new(PAYLOADS), options).unwrap();
    assert!(file.key_catalog().key_latest(b"zlib").unwrap().is_some());
}
