use froot::io::{ByteSource, MemorySource};
use froot::{ErrorKind, ParallelOptions, PrimitiveSlice, ReadOptions, RootFile};
use std::cell::Cell;

const MIXED: &[u8] = include_bytes!("fixtures/ttree_resident/autosave.root");
#[cfg(feature = "zlib")]
const DETACHED: &[u8] = include_bytes!("fixtures/ttree_resident/detached.root");

struct CountReads<'a> {
    data: &'a [u8],
    calls: &'a Cell<usize>,
}
impl ByteSource for CountReads<'_> {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }
    fn read_exact_at(&self, at: u64, out: &mut [u8]) -> std::io::Result<()> {
        self.calls.set(self.calls.get() + 1);
        MemorySource::new(self.data).read_exact_at(at, out)
    }
}

fn check_rows<S: ByteSource>(file: &RootFile<S>, count: usize) {
    let tree = file.tree("events").unwrap();
    let mut seen = 0;
    for (i, row) in tree.rows().unwrap().enumerate() {
        let row = row.unwrap();
        assert_eq!(row.get::<i32>("x").unwrap(), 100 + i as i32);
        assert_eq!(row.get::<i32>("n").unwrap(), (i % 6) as i32);
        let field = row.schema().field_named(b"a").unwrap().unwrap();
        let expected: Vec<_> = (0..i % 6).map(|j| (i * 10 + j) as f32 + 0.5).collect();
        assert_eq!(
            row.view().primitive_sequence(&field).unwrap().values(),
            PrimitiveSlice::F32(&expected)
        );
        if let Some(weights) = row.schema().field_named(b"weights").unwrap() {
            let doubles: Vec<_> = expected.iter().copied().map(f64::from).collect();
            assert_eq!(
                row.view().primitive_sequence(&weights).unwrap().values(),
                PrimitiveSlice::F64(&doubles)
            );
            let tracks = row.record("tracks").unwrap();
            let elements = tracks.field_named(b"elements").unwrap().unwrap();
            let points = tracks.sequence(&elements).unwrap();
            assert_eq!(points.len(), expected.len());
            for (j, weight) in doubles.into_iter().enumerate() {
                let point = points.row(j).unwrap();
                assert_eq!(point.get::<f64>("fX").unwrap(), i as f64);
                assert_eq!(point.get::<f64>("fY").unwrap(), j as f64);
                assert_eq!(point.get::<f64>("fZ").unwrap(), weight);
            }
        }
        seen += 1;
    }
    assert_eq!(seen, count);
    let items = tree.group("n").unwrap().repeat("x").unwrap();
    for row in items.lazy_rows().unwrap() {
        let row = row.unwrap();
        let i = row.entry() as i32;
        assert_eq!(row.get::<i32>("x").unwrap(), 100 + i);
        assert_eq!(
            row.get::<f32>("a").unwrap(),
            (i * 10 + row.index().unwrap() as i32) as f32 + 0.5
        );
    }
}

#[test]
fn autosaves_before_root_6_keep_scalar_and_counted_rows() {
    let cases: &[(&[u8], u32, u16, u16)] = &[
        #[cfg(feature = "zlib")]
        (
            include_bytes!("fixtures/ttree_resident/auto305.root"),
            30505,
            9,
            8,
        ),
        (
            include_bytes!("fixtures/ttree_resident/auto400.root"),
            40008,
            12,
            9,
        ),
        (
            include_bytes!("fixtures/ttree_resident/auto404.root"),
            40402,
            15,
            10,
        ),
        #[cfg(feature = "zlib")]
        (
            include_bytes!("fixtures/ttree_resident/auto510.root"),
            51000,
            15,
            10,
        ),
        (
            include_bytes!("fixtures/ttree_resident/auto522.root"),
            52200,
            16,
            11,
        ),
    ];
    for &(data, release, tree_version, branch_version) in cases {
        let file = RootFile::from_source(MemorySource::new(data), ReadOptions::default()).unwrap();
        assert_eq!(file.version(), release);
        let tree = file.tree("events").unwrap();
        let x = tree.schema().field_named(b"x").unwrap().unwrap();
        assert!(
            tree.schema()
                .metadata_classes()
                .any(|c| c.name == b"TTree" && c.version == tree_version)
        );
        assert!(
            x.metadata_classes()
                .any(|c| c.name == b"TBranch" && c.version == branch_version)
        );
        assert!(tree.prepare(&x).unwrap().explain().basket_count > 1);
        check_rows(&file, 120);
    }
}

#[test]
fn parallel_and_serial_reads_cross_the_last_external_basket() {
    let file = RootFile::from_source(MemorySource::new(MIXED), ReadOptions::default()).unwrap();
    check_rows(&file, 12);
    let tree = file.tree("events").unwrap();
    let x = tree.schema().field_named(b"x").unwrap().unwrap();
    let plan = tree.prepare(&x).unwrap();
    assert_eq!(plan.explain().basket_count, 3);
    assert!(!plan.explain().branches().next().unwrap().uses_entry_offsets);
    let a = tree.schema().field_named(b"a").unwrap().unwrap();
    let array = tree.prepare(&a).unwrap();
    let explanation = array.explain();
    let mut physical = explanation.branches();
    let counter = physical.next().unwrap();
    assert!(counter.is_count && counter.uses_entry_offsets);
    assert!(physical.next().unwrap().uses_entry_offsets);
    let mut reader = plan
        .parallel_reader(2..11, 6, 128, ParallelOptions::new(2, 1024).unwrap())
        .unwrap();
    let mut values = Vec::new();
    for batch in reader.batches() {
        let batch = batch.unwrap();
        values.extend_from_slice(batch.column(&x).unwrap().as_i32().unwrap());
    }
    assert_eq!(values, (102..111).collect::<Vec<_>>());
}

#[test]
fn resident_ranges_borrow_the_tree_buffer_without_refetching() {
    let calls = Cell::new(0);
    let file = RootFile::from_source(
        CountReads {
            data: MIXED,
            calls: &calls,
        },
        ReadOptions::default(),
    )
    .unwrap();
    let tree = file.tree("events").unwrap();
    let field = tree.schema().field_named(b"x").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    calls.set(0);
    let mut reader = plan.reader(8..11, 1, 4).unwrap();
    for expected in 108..111 {
        let batch = reader.try_next_batch().unwrap().unwrap();
        assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), &[expected]);
    }
    assert_eq!(calls.get(), 0);
}

#[cfg(feature = "zlib")]
#[test]
fn compressed_tree_with_multiple_resident_scalar_and_counted_baskets() {
    let file = RootFile::from_source(MemorySource::new(DETACHED), ReadOptions::default()).unwrap();
    check_rows(&file, 240);
    let tree = file.tree("events").unwrap();
    for (name, count) in [(b"x", 6), (b"n", 1), (b"a", 10)] {
        let field = tree.schema().field_named(name).unwrap().unwrap();
        assert_eq!(tree.prepare(&field).unwrap().explain().basket_count, count);
    }
}

// Find the first (outer) TBasket header inside the uncompressed TTree key.
// External baskets precede the tree, and the second key follows this header.
fn header_end(branch: u8) -> usize {
    let file = RootFile::from_source(MemorySource::new(MIXED), ReadOptions::default()).unwrap();
    let catalog = file.key_catalog();
    let key = catalog.key_latest(b"events").unwrap().unwrap();
    let start = key.offset() as usize + key.key_bytes() as usize;
    let mut tag = *b"\x07TBasket\x01x\x06events";
    tag[9] = branch;
    let at = MIXED[start..]
        .windows(tag.len())
        .position(|s| s == tag)
        .unwrap();
    start + at + tag.len() + 19
}

#[test]
fn unknown_resident_flags_leave_unrelated_branches_readable() {
    let mut bytes = MIXED.to_vec();
    bytes[header_end(b'a') - 1] = 41;
    let file = RootFile::from_source(MemorySource::new(bytes), ReadOptions::default()).unwrap();
    let tree = file.tree("events").unwrap();
    let a = tree.schema().field_named(b"a").unwrap().unwrap();
    assert_eq!(tree.prepare(&a).err().unwrap().kind, ErrorKind::Unsupported);
    assert_eq!(
        tree.branch::<i32>("x")
            .unwrap()
            .into_iter()
            .last()
            .unwrap()
            .unwrap(),
        111
    );
}

#[test]
fn reading_only_the_array_checks_its_counter_entry_width() {
    let mut bytes = MIXED.to_vec();
    // Slide the second entry forward one byte. The table is monotone
    // but its first counter is now five bytes wide.
    let offset = header_end(b'n') + 8;
    assert_eq!(&bytes[offset..offset + 4], &74u32.to_be_bytes());
    bytes[offset..offset + 4].copy_from_slice(&75u32.to_be_bytes());
    let file = RootFile::from_source(MemorySource::new(bytes), ReadOptions::default()).unwrap();
    let tree = file.tree("events").unwrap();
    let a = tree.schema().field_named(b"a").unwrap().unwrap();
    let plan = tree.prepare(&a).unwrap();
    let mut reader = plan.reader(0..1, 1, 128).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Malformed);
    assert_eq!(error.context, "invalid counted leaf counter width");
}

#[test]
fn invalid_resident_offsets_framing_and_row_counts_never_publish_data() {
    let x = header_end(b'x');
    let a = header_end(b'a');
    for (at, old, new) in [
        (a, 12, 11),        // count before the start offsets
        (a + 4, 70, 69),    // first row starts in the key
        (a + 16, 82, 73),   // decreasing
        (a + 48, 170, 191), // past fLast
        (x - 5, 90, 91),    // outside the counted pointer
        (x - 9, 5, 6),      // exceeds the tree's entry range
        (x - 13, 4, 8),     // wrong scalar width
    ] {
        let mut bytes = MIXED.to_vec();
        assert_eq!(
            u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()),
            old
        );
        bytes[at..at + 4].copy_from_slice(&u32::to_be_bytes(new));
        let file =
            RootFile::from_source(MemorySource::new(bytes.as_slice()), ReadOptions::default())
                .unwrap();
        let result = file.tree("events").and_then(|tree| {
            let mut rows = tree.rows()?;
            rows.next().unwrap().map(|_| ())
        });
        assert_eq!(result.unwrap_err().kind, ErrorKind::Malformed, "at {at}");
    }
}

#[cfg(all(feature = "zlib", any(unix, windows)))]
#[test]
fn skim_resident_entries_into_external_baskets() -> Result<(), Box<dyn std::error::Error>> {
    let file = RootFile::from_source(MemorySource::new(DETACHED), ReadOptions::default())?;
    let tree = file.tree("events")?;
    let name = "resident-skim.root";
    let saved = std::env::var_os("FROOT_SKIM_OUTPUT");
    let path = match &saved {
        Some(dir) => std::path::PathBuf::from(dir).join(name),
        None => std::env::temp_dir().join(format!("froot-{}-{name}", std::process::id())),
    };
    let mut writer = froot::create(&path)?;
    let mut skim = writer.create_tree("events", tree.schema())?;
    let keep: Vec<_> = (0..tree.entries()).step_by(7).collect();
    for row in tree.rows_for(&keep)? {
        skim.append(&row?)?;
    }
    writer.finish()?;
    let output = froot::open(&path)?;
    let values = output
        .tree("events")?
        .branch::<i32>("x")?
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(values, (100..340).step_by(7).collect::<Vec<_>>());
    drop(output);
    if saved.is_none() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

#[test]
fn a_selected_counted_branch_uses_the_same_entries_as_its_counter() {
    let file = RootFile::from_source(MemorySource::new(MIXED), ReadOptions::default()).unwrap();
    let tree = file.tree("events").unwrap();
    let selected = tree.select(["a", "x"]).unwrap();
    let batch = selected
        .batches_for(&[0, 4, 6, 11])
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(batch.branch::<i32>("x").unwrap(), [100, 104, 106, 111]);
    let a = batch
        .branch_column("a")
        .unwrap()
        .as_primitive_sequence()
        .unwrap();
    assert_eq!(a.offsets(), &[0, 0, 4, 4, 9]);
    assert_eq!(
        a.values(),
        PrimitiveSlice::F32(&[40.5, 41.5, 42.5, 43.5, 110.5, 111.5, 112.5, 113.5, 114.5])
    );
}
