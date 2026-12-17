use froot::{
    ErrorKind, FieldValues, FileWriter, ParallelOptions, PathWriter, PrimitiveSlice, PrimitiveType,
    RNTupleFieldTarget, RNTupleInput, RNTupleWriteField, RNTupleWriteTarget, ReadOptions, RootFile,
    TH1I, WriteCompression, WriteOptions, WriteStage, io::MemorySource,
};
use std::io::Cursor;

struct Case {
    setting: WriteCompression,
    enabled: bool,
    code: u32,
    tag: [u8; 3],
}

const CASES: [Case; 4] = [
    Case {
        setting: WriteCompression::Zlib { level: 4 },
        enabled: cfg!(feature = "zlib"),
        code: 104,
        tag: *b"ZL\x08",
    },
    Case {
        setting: WriteCompression::Lz4,
        enabled: cfg!(feature = "lz4"),
        code: 401,
        tag: *b"L4\x01",
    },
    Case {
        setting: WriteCompression::Zstd { level: 5 },
        enabled: cfg!(feature = "zstd"),
        code: 505,
        tag: *b"ZS\x01",
    },
    Case {
        setting: WriteCompression::Xz { level: 7 },
        enabled: cfg!(feature = "lzma"),
        code: 207,
        tag: *b"XZ\0",
    },
];

fn rejected(setting: WriteCompression, limit: u64, expected: ErrorKind) {
    let opts = WriteOptions::new(limit, 8)
        .unwrap()
        .with_compression(setting);
    let failure = FileWriter::new(Cursor::new(Vec::new()), b"events", b"x", opts)
        .err()
        .unwrap();
    assert_eq!(
        failure.error.kind, expected,
        "{setting:?}: {}",
        failure.error
    );
    assert_eq!(failure.progress.stage, WriteStage::Untouched);
    assert!(failure.destination.into_inner().is_empty());
}

#[test]
fn invalid_or_unavailable_compression_never_starts_a_file() {
    for level in [0, 10, 255] {
        for setting in [
            WriteCompression::Zlib { level },
            WriteCompression::Zstd { level },
            WriteCompression::Xz { level },
        ] {
            rejected(setting, 8_000_000, ErrorKind::InvalidRequest);
        }
    }
    for case in CASES {
        if !case.enabled {
            rejected(case.setting, 8_000_000, ErrorKind::Unsupported);
        } else {
            rejected(case.setting, 75_000, ErrorKind::ResourceLimit);
        }
    }
}

#[test]
fn parallel_baskets_are_identical_and_release_their_workspaces() {
    let values: Vec<i32> = (0..65536).map(|i| i % 7 - 3).collect();
    for case in CASES.into_iter().filter(|c| c.enabled) {
        let write = |limit| {
            let mut opts = WriteOptions::new(32_000_000, values.len())
                .unwrap()
                .with_compression(case.setting);
            if let Some(bytes) = limit {
                opts = opts.with_parallel_compression(ParallelOptions::new(3, bytes).unwrap());
            }
            let mut writer =
                FileWriter::new(Cursor::new(Vec::new()), b"events", b"x", opts).unwrap();
            let owner = writer.memory_budget();
            writer.append(&values).unwrap();
            writer.flush().unwrap();
            let active = owner.snapshot();
            let file = writer.finish().unwrap().destination.into_inner();
            assert!(owner.snapshot().retained_bytes < active.retained_bytes);
            (file, active)
        };
        let (serial, base) = write(None);
        let (parallel, workers) = write(Some(24_000_000));
        let (constrained, small) = write(Some(1000));
        assert!(workers.peak_bytes > base.peak_bytes, "{:?}", case.setting);
        assert_eq!(base.retained_bytes, workers.retained_bytes);
        assert_eq!(base.peak_bytes, small.peak_bytes);
        assert_eq!(serial, parallel);
        assert_eq!(serial, constrained);
    }
}

#[test]
fn compressed_tree_pages_and_labeled_histogram_share_one_writer()
-> Result<(), Box<dyn std::error::Error>> {
    const ROWS: usize = 48_000;
    let rows: Vec<i32> = (0..ROWS as i32).map(|n| n % 13 - 6).collect();
    for case in CASES.into_iter().filter(|c| c.enabled) {
        let name = format!("codec-{}.root", case.code);
        let path = std::env::temp_dir().join(format!("froot-{}-{name}", std::process::id()));
        let options = WriteOptions::new(32_000_000, ROWS)?
            .with_compression(case.setting)
            .with_parallel_compression(ParallelOptions::new(3, 24_000_000)?);
        let mut writer = PathWriter::create(&path, options)?;
        let root = writer.root();
        let tree = writer.add_scalar_tree(&root, b"events", b"x", PrimitiveType::I32)?;
        let fields = [RNTupleWriteField::Native(RNTupleFieldTarget {
            name: b"x",
            primitive: PrimitiveType::I32,
            dimensions: &[],
        })];
        let ntuple = writer.add_rntuple(
            &root,
            b"modern",
            RNTupleWriteTarget {
                fields: &fields,
                page_entries: ROWS,
                cluster_entries: ROWS,
                registry: None,
            },
        )?;
        writer.append_scalars(&tree, PrimitiveSlice::I32(&rows))?;
        writer.append_rntuple(
            &ntuple,
            &[RNTupleInput::Native(FieldValues::Scalar(
                PrimitiveSlice::I32(&rows),
            ))],
        )?;
        let cuts = TH1I::from_regular_bins(0., 3., [100, 75, 42])?
            .with_x_labels(["all", "selected", "accepted"])?;
        writer.write_object("cuts", &cuts)?;
        writer.finish()?;
        let data = std::fs::read(&path)?;
        std::fs::remove_file(path)?;
        assert_eq!(u32::from_be_bytes(data[33..37].try_into()?), case.code);
        let file = RootFile::from_source(
            MemorySource::new(&data[..]),
            ReadOptions::with_budget(16_000_000)?,
        )?;
        for name in [b"events".as_slice(), b"cuts"] {
            let keys = file.key_catalog();
            let key = keys.key_latest(name)?.unwrap();
            let start = key.offset() as usize + key.key_bytes() as usize;
            assert!(key.record_bytes() - u32::from(key.key_bytes()) < key.object_bytes());
            assert_eq!(data[start..start + 3], case.tag);
        }
        let tree = file.tree("events")?;
        let tuple = file.rntuple("modern")?;
        let branch = tree
            .branch::<i32>("x")?
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
        let field = tuple
            .field::<i32>("x")?
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(branch, rows);
        assert_eq!(field, rows);
        let cuts = file.object::<TH1I>("cuts")?;
        assert_eq!(cuts.x_label(2), Some("accepted".as_bytes()));
        assert_eq!(cuts.bin([2]), Some(42));
        // Neither the 192 kB page nor the basket can be raw.
        assert!(data.len() < ROWS * size_of::<i32>());
        if let Some(dir) = std::env::var_os("FROOT_CODEC_OUTPUT") {
            std::fs::write(std::path::Path::new(&dir).join(name), &data)?;
        }
    }
    Ok(())
}
