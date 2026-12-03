use froot::io::{ByteSource, MemorySource};
use froot::{ErrorKind, FieldHandle, PrimitiveType, ReadOptions, RootFile, Shape};

const EVENTS: &[u8] = include_bytes!("fixtures/physics_split/events.root");

fn child(field: &FieldHandle, name: &[u8]) -> FieldHandle {
    field
        .children()
        .unwrap()
        .find(|field| field.name() == name)
        .unwrap_or_else(|| {
            panic!(
                "missing {:?} under {:?}; fields are {:?}",
                name,
                field.name(),
                field
                    .children()
                    .unwrap()
                    .map(|child| (child.name().to_vec(), child.shape()))
                    .collect::<Vec<_>>()
            )
        })
}

#[test]
fn split_projection_uses_declared_base_and_member_paths() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let four = tree.schema().field_named(b"p4.").unwrap().unwrap();
    assert_eq!(four.shape(), Some(Shape::Record));
    let momentum = child(&four, b"fP");
    let x = child(&momentum, b"fX");
    assert_eq!(x.shape(), Some(Shape::Primitive(PrimitiveType::F64)));
    assert_eq!(
        tree.prepare(&x).unwrap().explain().physical_branch,
        b"p4.fP.fX"
    );
}

#[test]
fn split_values_are_retained_at_original_entries_without_other_members() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let four = tree.schema().field_named(b"p4.").unwrap().unwrap();
    let three = tree.schema().field_named(b"p3.").unwrap().unwrap();
    let energy = child(&four, b"fE");
    let x = child(&child(&four, b"fP"), b"fX");
    let uid = child(&child(&four, b"TObject"), b"fUniqueID");
    let bits = child(&child(&four, b"TObject"), b"fBits");
    let standalone_x = child(&three, b"fX");
    let unrelated = tree.schema().field_named(b"unrelated").unwrap().unwrap();
    assert_eq!(
        tree.prepare(&unrelated).err().unwrap().kind,
        ErrorKind::Unsupported
    );
    let mut retained = None;
    for (field, path) in [
        (&energy, b"p4.fE".as_slice()),
        (&x, b"p4.fP.fX"),
        (&uid, b"p4.TObject.fUniqueID"),
        (&bits, b"p4.TObject.fBits"),
        (&standalone_x, b"p3.fX"),
    ] {
        let plan = tree.prepare(field).unwrap();
        assert_eq!(plan.explain().physical_branch, path);
        let mut reader = plan.reader(2..8, 4, 64).unwrap();
        for batch in reader.batches() {
            let batch = batch.unwrap();
            for index in 0..batch.len() {
                let row = batch.row(index).unwrap();
                let entry = row.entry();
                match path {
                    b"p4.fE" => {
                        let expected = if entry == 3 {
                            -0.0
                        } else {
                            80.125 + entry as f64
                        };
                        assert_eq!(row.f64(field).unwrap().to_bits(), expected.to_bits());
                    }
                    b"p4.fP.fX" => assert_eq!(row.f64(field).unwrap(), entry as f64 + 0.25),
                    b"p4.TObject.fUniqueID" => {
                        assert_eq!(row.u32(field).unwrap(), 700 + entry as u32)
                    }
                    b"p4.TObject.fBits" => {
                        assert_eq!(row.u32(field).unwrap() & 0x00ff_ffff, 1 << 9)
                    }
                    _ => assert_eq!(row.f64(field).unwrap(), entry as f64 + 100.25),
                }
            }
            if path == b"p4.fE" && batch.entry_range() == (2..6) {
                assert_eq!(
                    batch.column(&x).err().unwrap().kind,
                    ErrorKind::InvalidHandle
                );
                retained = Some(batch);
            }
        }
    }
    let control = tree.schema().field_named(b"control").unwrap().unwrap();
    let plan = tree.prepare(&control).unwrap();
    let batch = plan
        .reader(0..2, 2, 10)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(
        batch.column(&control).unwrap().as_i32().unwrap(),
        &[-25, -12]
    );
    drop(plan);
    drop(tree);
    drop(file);
    let retained = retained.unwrap();
    assert_eq!(retained.entry_range(), 2..6);
    assert_eq!(
        retained.column(&energy).unwrap().as_f64().unwrap()[1].to_bits(),
        (-0.0f64).to_bits()
    );
}

#[test]
fn selected_split_member_reads_only_its_root_reported_baskets() {
    use std::cell::{Cell, RefCell};
    struct Source<'a> {
        gated: &'a Cell<bool>,
        reads: &'a RefCell<Vec<(u64, usize)>>,
        bytes: MemorySource<&'static [u8]>,
    }
    // ROOT reports these seek positions and physical lengths for p4.fP.fX.
    // See tests/fixtures/physics_split/manifest.json.
    const BASKETS: [(u64, usize); 3] = [(754, 101), (2283, 101), (3812, 101)];
    impl ByteSource for Source<'_> {
        fn len(&self) -> u64 {
            self.bytes.len()
        }
        fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> std::io::Result<()> {
            if self.gated.get() {
                let range = (offset, dst.len());
                assert!(
                    BASKETS.contains(&range),
                    "unselected physical read {range:?}"
                );
                self.reads.borrow_mut().push(range);
            }
            self.bytes.read_exact_at(offset, dst)
        }
    }
    let gated = Cell::new(false);
    let reads = RefCell::new(Vec::new());
    let file = RootFile::from_source(
        Source {
            gated: &gated,
            reads: &reads,
            bytes: MemorySource::new(EVENTS),
        },
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let four = tree.schema().field_named(b"p4.").unwrap().unwrap();
    let x = child(&child(&four, b"fP"), b"fX");
    let plan = tree.prepare(&x).unwrap();
    gated.set(true);
    assert_eq!(plan.explain().basket_count, BASKETS.len());
    assert!(plan.explain().reads_complete_baskets);
    let batch = plan
        .reader(1..8, 7, 56)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(
        batch.column(&x).unwrap().as_f64().unwrap(),
        [1.25, 2.25, 3.25, 4.25, 5.25, 6.25, 7.25]
    );
    assert_eq!(&*reads.borrow(), &BASKETS);
}

#[test]
fn ordinary_scalar_preparation_can_skip_an_unsupported_streamer_inventory() {
    let mut bytes = EVENTS.to_vec();
    let tag = b"TStreamerBasicType\0";
    let offset = bytes
        .windows(tag.len())
        .position(|window| window == tag)
        .unwrap();
    bytes[offset] = b'X';
    let file = RootFile::from_source(
        MemorySource::new(bytes.as_slice()),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let control = tree.schema().field_named(b"control").unwrap().unwrap();
    let plan = tree.prepare(&control).unwrap();
    let batch = plan
        .reader(0..2, 2, 8)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(
        batch.column(&control).unwrap().as_i32().unwrap(),
        &[-25, -12]
    );

    let four = tree.schema().field_named(b"p4.").unwrap().unwrap();
    let energy = child(&four, b"fE");
    let error = tree.prepare(&energy).err().unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(
        error.context,
        "streamer element kind outside admitted metadata profile"
    );
}

#[test]
fn unsupported_split_status_keeps_previous_batches_and_other_selections_usable() {
    let mut bytes = EVENTS.to_vec();
    // The manifest identifies the second p4.TObject.fBits basket, starting at entry 3.
    let seek = 1958usize;
    let key_bytes = u16::from_be_bytes(bytes[seek + 14..seek + 16].try_into().unwrap()) as usize;
    bytes[seek + key_bytes + 3] |= 16;
    let file = RootFile::from_source(
        MemorySource::new(bytes.as_slice()),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let four = tree.schema().field_named(b"p4.").unwrap().unwrap();
    let bits = child(&child(&four, b"TObject"), b"fBits");
    let plan = tree.prepare(&bits).unwrap();
    let mut reader = plan.reader(0..9, 3, 100).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    let baseline = file.accounting().retained_bytes;
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.read_context.unwrap().entries, Some(3..4));
    assert_eq!(file.accounting().retained_bytes, baseline);
    assert_eq!(
        first.row(2).unwrap().u32(&bits).unwrap() & 0x00ff_ffff,
        1 << 9
    );
    assert!(reader.try_next_batch().unwrap().is_none());
    let energy = child(&four, b"fE");
    let plan = tree.prepare(&energy).unwrap();
    let batch = plan
        .reader(3..4, 1, 8)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(
        batch.row(0).unwrap().f64(&energy).unwrap().to_bits(),
        (-0.0f64).to_bits()
    );
}
