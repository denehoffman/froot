use froot::{
    Error, ErrorKind, PrimitiveType, RNTupleEnvelopeExtent, RNTupleFieldRole, ReadOptions,
    RootFile, Shape, io::MemorySource,
};
use xxhash_rust::xxh3::xxh3_64;

const RAW: &[u8] = include_bytes!("fixtures/rntuple_discovery/mixed-raw.root");
const COMPRESSED: &[u8] = include_bytes!("fixtures/rntuple_discovery/compressed.root");

fn open<T: AsRef<[u8]>>(bytes: T, budget: u64) -> RootFile<MemorySource<T>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(budget).unwrap(),
    )
    .unwrap()
}

#[test]
fn rntuple_everyday_scans_align_structural_and_scalar_fields() {
    let file = open(RAW, 100_000);
    let ntuple = file.rntuple("events").unwrap();
    let selection = ntuple.select(["event", "hits", "pair"]).unwrap();
    let mut rows = selection.rows().unwrap();
    let first = rows.next().unwrap().unwrap();
    let second = rows.next().unwrap().unwrap();
    assert_eq!(first.entry(), 0);
    assert_eq!(second.entry(), 1);
    assert_eq!(second.get::<i32>("event").unwrap(), 99);
    assert!(rows.next().is_none());
    assert_eq!(first.get::<i32>("event").unwrap(), 42);
    let pair = first.schema().field_named(b"pair").unwrap().unwrap();
    assert_eq!(first.view().fixed_array(&pair).unwrap().values().len(), 2);
    let hits = first.schema().field_named(b"hits").unwrap().unwrap();
    assert_eq!(
        first.view().primitive_sequence(&hits).unwrap().values(),
        froot::PrimitiveSlice::I32(&[1, 2, 3])
    );
    let mut batches = selection.batches().unwrap();
    let batch = batches.next().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 0..1);
    assert_eq!(batch.field::<i32>("event").unwrap(), &[42]);
    assert!(batch.field::<f32>("event").is_err());
    assert_eq!(batches.next().unwrap().unwrap().entry_range(), 1..2);
    assert!(batches.next().is_none());
}

#[test]
fn rntuple_everyday_scalar_fields_can_be_iterated_or_read_as_slices() {
    let file = open(RAW, 100_000);
    let ntuple = file.rntuple(b"events").unwrap();
    let field = ntuple.field::<i32>("event").unwrap();
    assert_eq!(
        field.batches().unwrap().next().unwrap().unwrap().as_slice(),
        &[42, 99]
    );
    assert_eq!(
        field.into_iter().collect::<Result<Vec<_>, _>>().unwrap(),
        [42, 99]
    );
    assert!(ntuple.field::<i32>("hits").is_err());
    assert!(ntuple.field::<i32>("missing").is_err());
    assert!(ntuple.select(["event", "event"]).is_err());
    assert_eq!(ntuple.rows().unwrap().count(), 2);
}

#[test]
#[cfg(feature = "zstd")]
fn everyday_rntuple_scans_report_entries_even_without_fields() {
    let bytes = include_bytes!("fixtures/rntuple_discovery/empty-schema.root");
    let file = open(bytes, 100_000);
    let ntuple = file.rntuple("events").unwrap();
    let mut batches = ntuple.batches().unwrap();
    let batch = batches.next().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 0..2);
    assert!(batch.first_field().is_none());
    assert!(batches.next().is_none());
    let rows = ntuple
        .rows()
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(
        rows.iter().map(|row| row.entry()).collect::<Vec<_>>(),
        [0, 1]
    );
    assert!(rows[0].get::<i32>("missing").is_err());
}

#[test]
fn discovers_native_fields_columns_and_entries_in_an_ordinary_root_file() {
    let file = open(RAW, 100_000);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let ntuple = file.open_rntuple(&key).unwrap();
    assert_eq!(ntuple.key_name(), b"events");
    assert_eq!(ntuple.key_cycle(), 1);
    assert_eq!(ntuple.key_offset(), key.offset());
    assert_eq!(ntuple.directory_offset(), file.root_directory().offset());
    assert!(std::ptr::eq(ntuple.source(), file.source()));
    assert_eq!(ntuple.name(), "events");
    assert_eq!(ntuple.description(), "event metadata");
    assert!(ntuple.writer_identifier().contains("ROOT"));
    let version = ntuple.version();
    assert_eq!(
        (version.epoch, version.major, version.minor, version.patch),
        (1, 0, 2, 0)
    );
    assert_eq!(ntuple.anchor_class_version(), 2);
    let capabilities = ntuple.capabilities();
    assert!(capabilities.discover);
    assert!(capabilities.read);
    assert!(!capabilities.write);
    let hits = ntuple.schema().field_named(b"hits").unwrap().unwrap();
    assert_eq!(hits.shape(), Some(Shape::Sequence));
    assert_eq!(hits.sequence_primitive(), Some(PrimitiveType::I32));
    assert_eq!(ntuple.prepare(&hits).unwrap().physical_columns().count(), 2);
    assert_eq!(ntuple.entries(), 2);
    let fields: Vec<_> = ntuple
        .fields()
        .map(|field| {
            (
                field.id.index(),
                field.parent.map(|id| id.index()),
                field.name,
                field.type_name,
                field.repetitions,
            )
        })
        .collect();
    assert_eq!(
        fields,
        [
            (0, None, "event", "std::int32_t", None),
            (1, None, "hits", "std::vector<std::int32_t>", None),
            (2, Some(1), "_0", "std::int32_t", None),
            (3, None, "pair", "std::array<float,2>", Some(2)),
            (4, Some(3), "_0", "float", None),
        ]
    );
    let columns: Vec<_> = ntuple
        .physical_columns()
        .iter()
        .map(|column| {
            (
                column.id.index(),
                column.field.index(),
                column.type_code,
                column.bits_on_storage,
            )
        })
        .collect();
    assert_eq!(
        columns,
        [(0, 0, 7, 32), (1, 1, 15, 64), (2, 2, 7, 32), (3, 4, 12, 32)]
    );
    assert_eq!(
        ntuple
            .cluster_groups()
            .iter()
            .map(|group| (group.first_entry, group.entry_span, group.clusters))
            .collect::<Vec<_>>(),
        [(0, 1, 1), (1, 1, 1)]
    );
    let legacy = keys.key_latest(b"legacy").unwrap().unwrap();
    assert_eq!(
        keys.key_latest(b"label").unwrap().unwrap().class_name(),
        b"TNamed"
    );
    assert_eq!(file.open_tree(&legacy).unwrap().entries(), 1);
    assert_eq!(
        file.open_rntuple(&legacy).err().unwrap().kind,
        ErrorKind::Unsupported
    );
}

#[test]
fn opens_nested_empty_rntuple_only_through_its_owner() {
    let file = open(RAW, 100_000);
    let foreign = open(RAW, 100_000);
    let root = file.root_directory();
    let nested = root
        .open_directory(&root.key_latest(b"hits.v1").unwrap().unwrap())
        .unwrap();
    let key = nested.key_latest(b"empty").unwrap().unwrap();
    assert_eq!(
        file.open_rntuple(&key).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    assert_eq!(
        foreign.open_rntuple(&key).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    let ntuple = nested.open_rntuple(&key).unwrap();
    assert_eq!(ntuple.directory_offset(), nested.offset());
    drop(nested);
    assert_eq!(ntuple.key_name(), b"empty");
    assert_eq!(ntuple.entries(), 0);
    assert!(ntuple.cluster_groups().is_empty());
    assert_eq!(ntuple.fields().next().unwrap().name, "value");
}

#[test]
fn compressed_metadata_uses_the_existing_codec_features() {
    let file = open(COMPRESSED, 1_000_000);
    let keys = file.key_catalog();
    let result = file.open_rntuple(&keys.key_latest(b"events").unwrap().unwrap());
    #[cfg(feature = "zlib")]
    {
        let ntuple = result.unwrap();
        assert!(ntuple.capabilities().read);
        assert_eq!(ntuple.entries(), 2);
        assert_eq!(ntuple.description(), "z".repeat(2048));
        assert_eq!(
            ntuple
                .physical_columns()
                .iter()
                .map(|column| column.type_code)
                .collect::<Vec<_>>(),
            [19, 27, 19, 24]
        );
        assert!(ntuple.header().stored_bytes < ntuple.header().decoded_bytes);
        assert!(ntuple.footer().stored_bytes < ntuple.footer().decoded_bytes);
        let event = ntuple.schema().field_named(b"event").unwrap().unwrap();
        let plan = ntuple.prepare(&event).unwrap();
        let mut reader = plan.reader(0..2, 2, 16).unwrap();
        let batch = reader.try_next_batch().unwrap().unwrap();
        assert_eq!(batch.column(&event).unwrap().as_i32().unwrap(), [42, 99]);
        let hits = ntuple.schema().field_named(b"hits").unwrap().unwrap();
        let plan = ntuple.prepare(&hits).unwrap();
        let mut reader = plan.reader(0..2, 2, 8192).unwrap();
        let expected: [&[i32]; 2] = [&[1, 2, 3], &[]];
        for batch in reader.batches() {
            let batch = batch.unwrap();
            let hits_columns = batch
                .column(&hits)
                .unwrap()
                .as_primitive_sequence()
                .unwrap();
            for (row, entry) in batch.entry_range().enumerate() {
                let froot::PrimitiveSlice::I32(values) = hits_columns.row(row).unwrap().values()
                else {
                    panic!("expected i32 vector elements");
                };
                assert_eq!(values, expected[entry as usize]);
            }
        }
        assert_eq!(reader.next_entry(), 2);
    }
    #[cfg(not(feature = "zlib"))]
    assert_eq!(result.err().unwrap().kind, ErrorKind::Unsupported);
}

struct RawMetadata {
    anchor: usize,
    header: RNTupleEnvelopeExtent,
    footer: RNTupleEnvelopeExtent,
    page_lists: [RNTupleEnvelopeExtent; 2],
}

fn raw_metadata() -> RawMetadata {
    let file = open(RAW, 100_000);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let ntuple = file.open_rntuple(&key).unwrap();
    RawMetadata {
        anchor: key.offset() as usize + usize::from(key.key_bytes()),
        header: ntuple.header(),
        footer: ntuple.footer(),
        page_lists: [
            ntuple.cluster_groups()[0].page_list,
            ntuple.cluster_groups()[1].page_list,
        ],
    }
}

fn mutate_anchor(bytes: &mut [u8], offset: usize, edit: impl FnOnce(&mut [u8])) {
    let anchor = &mut bytes[offset..offset + 78];
    edit(&mut anchor[..70]);
    let checksum = xxh3_64(&anchor[6..70]);
    anchor[70..].copy_from_slice(&checksum.to_be_bytes());
}

fn mutate_envelope(
    bytes: &mut [u8],
    extent: RNTupleEnvelopeExtent,
    edit: impl FnOnce(&mut [u8]),
) -> u64 {
    assert_eq!(extent.stored_bytes, extent.decoded_bytes);
    let start = extent.offset as usize;
    let end = start + extent.stored_bytes as usize;
    edit(&mut bytes[start..end - 8]);
    let checksum = xxh3_64(&bytes[start..end - 8]);
    bytes[end - 8..end].copy_from_slice(&checksum.to_le_bytes());
    checksum
}

fn rejection(bytes: &[u8], kind: ErrorKind, context: &'static str) -> Error {
    let file = open(bytes, 100_000);
    let keys = file.key_catalog();
    let retained = file.accounting().retained_bytes;
    let error = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .err()
        .unwrap();
    assert_eq!((error.kind, error.context), (kind, context), "{error:?}");
    assert_eq!(file.accounting().retained_bytes, retained);
    error
}

#[test]
fn checks_anchor_checksum_epoch_and_extent_before_loading_metadata() {
    let layout = raw_metadata();
    let mut bytes = RAW.to_vec();
    bytes[layout.anchor + 12] ^= 1;
    rejection(
        &bytes,
        ErrorKind::Malformed,
        "RNTuple anchor checksum mismatch",
    );

    let mut bytes = RAW.to_vec();
    mutate_anchor(&mut bytes, layout.anchor, |anchor| {
        anchor[6..8].copy_from_slice(&2u16.to_be_bytes())
    });
    rejection(
        &bytes,
        ErrorKind::Unsupported,
        "unsupported RNTuple format epoch",
    );

    let mut bytes = RAW.to_vec();
    mutate_anchor(&mut bytes, layout.anchor, |anchor| {
        anchor[14..22].copy_from_slice(&u64::MAX.to_be_bytes())
    });
    let error = rejection(
        &bytes,
        ErrorKind::Malformed,
        "invalid RNTuple envelope extent",
    );
    assert_eq!(error.offset, u64::MAX);
}

#[test]
fn verifies_envelope_types_checksums_and_association_separately() {
    let layout = raw_metadata();
    for extent in [layout.header, layout.footer, layout.page_lists[0]] {
        let mut bytes = RAW.to_vec();
        bytes[(extent.offset + extent.stored_bytes - 1) as usize] ^= 1;
        let error = rejection(
            &bytes,
            ErrorKind::Malformed,
            "RNTuple envelope checksum mismatch",
        );
        assert_eq!(
            (error.offset, error.requested_bytes),
            (extent.offset, extent.stored_bytes)
        );
    }

    let mut bytes = RAW.to_vec();
    mutate_envelope(&mut bytes, layout.header, |header| header[0] = 2);
    rejection(
        &bytes,
        ErrorKind::Malformed,
        "RNTuple envelope type or length mismatch",
    );

    let mut bytes = RAW.to_vec();
    mutate_envelope(&mut bytes, layout.footer, |footer| footer[16] ^= 1);
    rejection(
        &bytes,
        ErrorKind::Malformed,
        "RNTuple envelope does not match its header checksum",
    );

    let mut bytes = RAW.to_vec();
    mutate_envelope(&mut bytes, layout.page_lists[1], |page_list| {
        page_list[8] ^= 1
    });
    rejection(
        &bytes,
        ErrorKind::Malformed,
        "RNTuple envelope does not match its header checksum",
    );
}

fn field_list_start(header: &[u8]) -> usize {
    let mut offset = 16;
    for _ in 0..3 {
        let len = u32::from_le_bytes(header[offset..offset + 4].try_into().unwrap());
        offset += 4 + len as usize;
    }
    offset
}

#[test]
fn rejects_critical_flags_and_out_of_bounds_schema_frames() {
    let layout = raw_metadata();
    let mut bytes = RAW.to_vec();
    mutate_envelope(&mut bytes, layout.header, |header| header[15] = 128);
    rejection(
        &bytes,
        ErrorKind::Unsupported,
        "RNTuple envelope uses unsupported feature flags",
    );

    let mut bytes = RAW.to_vec();
    mutate_envelope(&mut bytes, layout.header, |header| {
        let count = field_list_start(header) + 8;
        header[count..count + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    });
    rejection(
        &bytes,
        ErrorKind::Malformed,
        "RNTuple item count exceeds list frame",
    );

    let mut bytes = RAW.to_vec();
    mutate_envelope(&mut bytes, layout.header, |header| {
        let parent = field_list_start(header) + 12 + 8 + 8;
        header[parent..parent + 4].copy_from_slice(&4u32.to_le_bytes());
    });
    rejection(
        &bytes,
        ErrorKind::Malformed,
        "RNTuple field parent must precede the child",
    );

    let mut bytes = RAW.to_vec();
    mutate_envelope(&mut bytes, layout.header, |header| header[20] = 0xff);
    rejection(
        &bytes,
        ErrorKind::Malformed,
        "invalid UTF-8 in RNTuple metadata",
    );

    let mut bytes = RAW.to_vec();
    mutate_envelope(&mut bytes, layout.header, |header| {
        let fields = field_list_start(header);
        let size = i64::from_le_bytes(header[fields..fields + 8].try_into().unwrap());
        let first_column = fields + size.unsigned_abs() as usize + 12;
        header[first_column + 10..first_column + 12].copy_from_slice(&64u16.to_le_bytes());
    });
    rejection(
        &bytes,
        ErrorKind::Malformed,
        "RNTuple column width does not match its encoding",
    );
}

#[test]
fn discovers_unfamiliar_same_epoch_metadata_with_zero_features() {
    let layout = raw_metadata();
    let mut bytes = RAW.to_vec();
    mutate_anchor(&mut bytes, layout.anchor, |anchor| {
        anchor[8..10].copy_from_slice(&3u16.to_be_bytes())
    });
    let checksum = mutate_envelope(&mut bytes, layout.header, |header| {
        let structure = field_list_start(header) + 12 + 8 + 12;
        header[structure..structure + 2].copy_from_slice(&0x99u16.to_le_bytes());
        header[structure + 3] = 128; // An unknown non-critical field flag.
    });
    mutate_envelope(&mut bytes, layout.footer, |footer| {
        footer[16..24].copy_from_slice(&checksum.to_le_bytes())
    });
    for extent in layout.page_lists {
        mutate_envelope(&mut bytes, extent, |page_list| {
            page_list[8..16].copy_from_slice(&checksum.to_le_bytes())
        });
    }
    let file = open(bytes, 100_000);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(ntuple.version().major, 3);
    assert_eq!(
        ntuple.fields().next().unwrap().role,
        RNTupleFieldRole::Unknown(0x99)
    );
    assert_eq!(
        ntuple.fields().nth(1).unwrap().role,
        RNTupleFieldRole::Collection
    );
}

#[test]
fn discovery_is_budgeted_and_retryable_after_pressure() {
    let file = open(RAW, 100_000);
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let baseline = file.accounting();
    let pressure = file
        .memory_budget()
        .reserve(baseline.limit_bytes - baseline.retained_bytes - 200)
        .unwrap();
    let pressured = file.accounting().retained_bytes;
    let failure = file.open_rntuple(&key).err().unwrap();
    assert_eq!(
        (failure.kind, failure.context),
        (ErrorKind::ResourceLimit, "RNTuple envelope")
    );
    assert_eq!(file.accounting().retained_bytes, pressured);
    drop(pressure);
    let ntuple = file.open_rntuple(&key).unwrap();
    assert!(file.accounting().retained_bytes > baseline.retained_bytes);
    drop(ntuple);
    assert_eq!(file.accounting().retained_bytes, baseline.retained_bytes);
}
