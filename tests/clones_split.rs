use froot::io::{ByteSource, MemorySource};
use froot::{
    DecodeTransport, DecoderRegistry, ErrorKind, FieldHandle, ReadOptions, RootFile, Shape,
};

const EVENTS: &[u8] = include_bytes!("fixtures/clones_split/events.root");
const LENGTHS: [usize; 12] = [0, 3, 1, 5, 0, 0, 4, 1, 0, 6, 2, 1];

#[test]
fn split_collections_preserve_entries_and_slots_across_unequal_baskets() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let catalog = file.key_catalog();
    let tree_key = catalog.key_latest(b"events").unwrap().unwrap();
    let tree = file.open_tree(&tree_key).unwrap();
    for branch in [b"p4s", b"v3s"] {
        let field = tree.schema().field_named(branch).unwrap().unwrap();
        assert_eq!(field.shape(), Some(Shape::Sequence));
        assert_eq!(field.element_shape(), Some(Shape::Record));
        let plan = tree.prepare(&field).unwrap();
        assert_eq!(plan.transport(), Some(DecodeTransport::Split));
        let four = branch == b"p4s";
        let explanation = plan.explain();
        let mut branches = explanation.branches();
        let count = branches.next().unwrap();
        assert_eq!(
            (count.name, count.basket_count, count.is_count),
            (branch.as_slice(), 4, true)
        );
        assert_eq!(branches.count(), if four { 8 } else { 5 });
        let source = plan.source_class().unwrap();
        assert_eq!(
            source.name(),
            if four {
                b"TLorentzVector".as_slice()
            } else {
                b"TVector3"
            }
        );
        assert_eq!(source.version(), if four { 4 } else { 3 });
        let mut reader = plan.reader(0..12, 5, 25_000).unwrap();
        let mut seen = 0;
        for result in reader.batches() {
            let batch = result.unwrap();
            let sequences = batch.column(plan.field()).unwrap().as_sequence().unwrap();
            assert_eq!(
                sequences.source_class().unwrap().checksum(),
                source.checksum()
            );
            for row in 0..batch.len() {
                let entry = batch.entry_at(row).unwrap() as usize;
                assert_eq!(entry, seen);
                seen += 1;
                let slots = sequences.row(row).unwrap();
                assert_eq!(slots.len(), LENGTHS[entry]);
                for slot in 0..slots.len() {
                    let particle = slots.row(slot).unwrap();
                    let base = particle
                        .record(&particle.field_named(b"TObject").unwrap().unwrap())
                        .unwrap();
                    let id = base
                        .u32(&base.field_named(b"fUniqueID").unwrap().unwrap())
                        .unwrap();
                    assert_eq!(
                        id,
                        (1000 * entry + slot) as u32 + if four { 0 } else { 50000 }
                    );
                    let bits = base
                        .u32(&base.field_named(b"fBits").unwrap().unwrap())
                        .unwrap();
                    assert_eq!(bits, if four { 1 << 9 } else { 1 << 8 });
                    let x = 100. * entry as f64 + slot as f64 + 0.25;
                    let (vector, x) = if four {
                        let energy = if entry == 3 && slot == 0 {
                            -0.0
                        } else {
                            x + 10.
                        };
                        assert_eq!(
                            particle
                                .f64(&particle.field_named(b"fE").unwrap().unwrap())
                                .unwrap()
                                .to_bits(),
                            energy.to_bits()
                        );
                        (
                            particle
                                .record(&particle.field_named(b"fP").unwrap().unwrap())
                                .unwrap(),
                            x,
                        )
                    } else {
                        (particle, x + 50.)
                    };
                    for (component, expected) in [(b"fX", x), (b"fY", -x), (b"fZ", x + 0.5)] {
                        assert_eq!(
                            vector
                                .f64(&vector.field_named(component).unwrap().unwrap())
                                .unwrap(),
                            expected
                        );
                    }
                }
            }
        }
        assert_eq!(seen, LENGTHS.len());
    }
}

fn child(field: &FieldHandle, name: &[u8]) -> FieldHandle {
    field
        .children()
        .unwrap()
        .find(|member| member.name() == name)
        .unwrap()
}

#[test]
fn selected_momentum_member_reads_only_its_baskets_and_the_count_dependency() {
    use std::cell::{Cell, RefCell};

    // Exact basket positions for entries 1..9 from the independent ROOT manifest.
    const BASKETS: &[(u64, usize)] = &[
        (670, 112),
        (3036, 96),
        (4912, 104),
        (1348, 170),
        (2946, 90),
        (3522, 90),
        (4774, 138),
    ];
    struct Source<'a> {
        gated: &'a Cell<bool>,
        reads: &'a RefCell<Vec<(u64, usize)>>,
    }
    impl ByteSource for Source<'_> {
        fn len(&self) -> u64 {
            EVENTS.len() as u64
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
            MemorySource::new(EVENTS).read_exact_at(offset, dst)
        }
    }
    let gated = Cell::new(false);
    let reads = RefCell::new(Vec::new());
    let file = RootFile::from_source(
        Source {
            gated: &gated,
            reads: &reads,
        },
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let four = tree.schema().field_named(b"p4s").unwrap().unwrap();
    let x = child(&child(&four, b"fP"), b"fX");
    let plan = tree
        .prepare_with_registry(&x, &DecoderRegistry::empty())
        .unwrap();
    assert_eq!(plan.transport(), Some(DecodeTransport::Split));
    assert_eq!(plan.explain().physical_branch, b"p4s.fP.fX");
    assert_eq!(
        plan.explain()
            .branches()
            .map(|branch| (
                branch.name,
                branch.basket_count,
                branch.is_count,
                branch.uses_entry_offsets
            ))
            .collect::<Vec<_>>(),
        [
            (b"p4s".as_slice(), 4, true, true),
            (b"p4s.fP.fX", 6, false, true)
        ]
    );
    gated.set(true);
    let mut reader = plan.reader(1..9, 8, 64).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 1..9);
    let values = batch.column(plan.field()).unwrap().as_sequence().unwrap();
    assert_eq!(values.offsets(), [0, 3, 4, 9, 9, 9, 13, 14, 14]);
    let flat = values.elements();
    assert!(flat.field_named(b"fE").unwrap().is_none());
    let momentum = flat
        .column(&flat.field_named(b"fP").unwrap().unwrap())
        .unwrap()
        .as_record()
        .unwrap();
    assert!(momentum.field_named(b"fY").unwrap().is_none());
    let x = momentum
        .column(&momentum.field_named(b"fX").unwrap().unwrap())
        .unwrap()
        .as_f64()
        .unwrap();
    assert_eq!(
        x,
        [
            100.25, 101.25, 102.25, 200.25, 300.25, 301.25, 302.25, 303.25, 304.25, 600.25, 601.25,
            602.25, 603.25, 700.25
        ]
    );
    assert_eq!(&*reads.borrow(), BASKETS);
}

#[test]
fn failed_split_entries_release_unpublished_values_and_keep_earlier_batches() {
    // Count and second status value for entry 6, traced in the ROOT manifest.
    for (offset, replacement, kind, slot) in [
        (4984, 3u32, ErrorKind::Malformed, None),
        (4984, u32::MAX, ErrorKind::Malformed, None),
        (5220, 0x210, ErrorKind::Unsupported, Some(1)),
    ] {
        let mut bytes = EVENTS.to_vec();
        bytes[offset..offset + 4].copy_from_slice(&replacement.to_be_bytes());
        let file = RootFile::from_source(
            MemorySource::new(bytes),
            ReadOptions::with_budget(800_000).unwrap(),
        )
        .unwrap();
        let keys = file.key_catalog();
        let tree = file
            .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let plan = tree
            .prepare(&tree.schema().field_named(b"p4s").unwrap().unwrap())
            .unwrap();
        let mut reader = plan.reader(0..12, 4, 25_000).unwrap();
        let first = reader.try_next_batch().unwrap().unwrap();
        let baseline = file.accounting().retained_bytes;
        let error = reader.try_next_batch().err().unwrap();
        assert_eq!(error.kind, kind, "{error}");
        assert_eq!(error.element_index(), slot);
        assert_eq!(error.read_context.as_ref().unwrap().entries, Some(6..7));
        assert_eq!(
            error.object_context().unwrap().transport,
            DecodeTransport::Split
        );
        assert_eq!(file.accounting().retained_bytes, baseline);
        assert!(reader.try_next_batch().unwrap().is_none());
        assert_eq!(first.entry_range(), 0..4);
        assert_eq!(
            first
                .column(plan.field())
                .unwrap()
                .as_sequence()
                .unwrap()
                .row(3)
                .unwrap()
                .len(),
            5
        );
        let scalar = tree
            .prepare(&tree.schema().field_named(b"control").unwrap().unwrap())
            .unwrap();
        let batch = scalar
            .reader(6..7, 1, 4)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap();
        assert_eq!(
            batch.column(scalar.field()).unwrap().as_i32().unwrap(),
            [17]
        );
    }
}

#[test]
fn selected_split_vectors_align_members_and_counts() -> Result<(), froot::Error> {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000)?,
    )?;
    let tree = file.tree("events")?;
    let selected = tree.select(["p4s", "v3s"])?;
    let keep = [1, 4, 9, 11];
    let batch = selected.batches_for(&keep)?.next().unwrap()?;
    assert_eq!(batch.entries(), keep);
    for name in ["p4s", "v3s"] {
        let sequence = batch.branch_column(name)?.as_sequence()?;
        assert_eq!(sequence.offsets(), [0, 3, 3, 9, 10]);
        let vector = sequence.row(2)?.row(5)?;
        if name == "p4s" {
            assert_eq!(vector.get::<f64>("fE")?, 915.25);
        } else {
            assert_eq!(vector.get::<f64>("fX")?, 955.25);
        }
    }
    Ok(())
}
