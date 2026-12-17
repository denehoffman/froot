use froot::{
    DecodeTransport, Error, ErrorKind, EventBatch, EventMapping, FieldHandle, FixedArrayColumns,
    PrimitiveSlice, ReadOptions, RecordColumns, RootFile, SequenceColumns, SequenceView, Shape,
    io::{ByteSource, MemorySource},
};

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap()
}

fn child(field: &FieldHandle, name: &[u8]) -> FieldHandle {
    field
        .children()
        .unwrap()
        .find(|child| child.name() == name)
        .unwrap()
}

struct MomentumX;

impl EventMapping for MomentumX {
    type Binding = (FieldHandle, FieldHandle, FieldHandle);
    type Columns<'b> = &'b [f64];
    type View<'b> = f64;

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        let momentum = child(field, b"fP");
        let x = child(&momentum, b"fX");
        Ok((field.clone(), momentum, x))
    }
    fn bind_batch<'b>(
        (root, momentum, x): &Self::Binding,
        batch: &'b EventBatch,
    ) -> Result<Self::Columns<'b>, Error> {
        batch
            .column(root)?
            .as_record()?
            .column(momentum)?
            .as_record()?
            .column(x)?
            .as_f64()
    }
    fn view<'b>(columns: &Self::Columns<'b>, row: usize) -> Self::View<'b> {
        columns[row]
    }
}

fn record_members(record: RecordColumns<'_>) -> Vec<Vec<u8>> {
    record.fields().map(|field| field.name().to_vec()).collect()
}

#[test]
fn unsplit_members_keep_the_record_path_and_report_the_parent_decode() {
    let file = open(include_bytes!("fixtures/ttree_projection/events.root"));
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let root = tree.schema().field_named(b"p4").unwrap().unwrap();
    let plan = tree
        .prepare_members(&root, &[&[b"fP", b"fX"], &[b"TObject", b"fUniqueID"]])
        .unwrap();
    let explanation = plan.explain();
    assert_eq!(explanation.physical_branch, b"p4");
    assert!(explanation.decodes_enclosing_object);
    let mapping = plan.prepare_mapping::<MomentumX>().unwrap();
    let batch = plan
        .reader(127..131, 4, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let field = plan.field().clone();
    let momentum = child(&field, b"fP");
    let x = child(&momentum, b"fX");
    // Exact top-level lookup must not expose fields from nested records.
    assert!(batch.schema().field_named(b"fP").unwrap().is_none());
    assert!(batch.schema().field_named(b"fX").unwrap().is_none());
    let foreign = child(&tree.prepare(&root).unwrap().field().clone(), b"fE");
    drop(plan);
    drop(keys);
    drop(tree);
    drop(file);
    let p4 = batch.column(&field).unwrap().as_record().unwrap();
    assert_eq!(record_members(p4), [b"TObject".to_vec(), b"fP".to_vec()]);
    assert!(p4.field_named(b"fE").unwrap().is_none());
    assert_eq!(
        p4.column(&foreign).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    let momentum = p4.column(&momentum).unwrap().as_record().unwrap();
    assert_eq!(record_members(momentum), [b"fX".to_vec()]);
    let dynamic = momentum.column(&x).unwrap().as_f64().unwrap();
    assert_eq!(dynamic, [127.125, 128.125, 129.125, 130.125]);
    let typed = batch.view_as(&mapping).unwrap();
    for (row, value) in dynamic.iter().copied().enumerate() {
        assert_eq!(typed.row(row).unwrap(), value);
    }
    let mut writer = froot::FileWriter::new_record_tree(
        std::io::Cursor::new(Vec::new()),
        b"events",
        b"p4",
        froot::EncodeTarget::objectwise(b"TLorentzVector", 4),
        &froot::EncoderRegistry::standard(),
        froot::WriteOptions::new(250_000, 3).unwrap(),
    )
    .unwrap();
    assert_eq!(
        writer.append_records(p4).unwrap_err().kind,
        ErrorKind::InvalidRequest
    );
    assert_eq!(writer.entries(), 0);
}

#[test]
fn split_records_fetch_only_the_selected_physical_members() {
    use std::cell::{Cell, RefCell};

    // ROOT reports these baskets for the two selected members over entries 2..6.
    const BASKETS: [(u64, usize); 4] = [(218, 101), (644, 101), (1747, 101), (2173, 101)];
    const INPUT: &[u8] = include_bytes!("fixtures/physics_split/events.root");
    struct Source<'a> {
        gated: &'a Cell<bool>,
        reads: &'a RefCell<Vec<(u64, usize)>>,
        bytes: MemorySource<&'static [u8]>,
    }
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
            bytes: MemorySource::new(INPUT),
        },
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let root = tree.schema().field_named(b"p4.").unwrap().unwrap();
    let plan = tree
        .prepare_members(&root, &[&[b"fP", b"fX"], &[b"TObject", b"fUniqueID"]])
        .unwrap();
    let work = plan.explain();
    assert!(!work.decodes_enclosing_object);
    let mut branches = work
        .branches()
        .map(|branch| branch.name)
        .collect::<Vec<_>>();
    branches.sort_unstable();
    assert_eq!(branches, [b"p4.TObject.fUniqueID".as_slice(), b"p4.fP.fX"]);
    assert_eq!(plan.source_class().unwrap().version(), 4);
    let mapping = plan.prepare_mapping::<MomentumX>().unwrap();
    gated.set(true);
    let batch = plan
        .reader(2..6, 4, 120)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let p4 = batch.column(plan.field()).unwrap().as_record().unwrap();
    let base = child(plan.field(), b"TObject");
    let uid = child(&base, b"fUniqueID");
    assert_eq!(
        p4.column(&base)
            .unwrap()
            .as_record()
            .unwrap()
            .column(&uid)
            .unwrap()
            .as_u32()
            .unwrap(),
        [702, 703, 704, 705]
    );
    let typed = batch.view_as(&mapping).unwrap();
    assert_eq!(typed.rows().collect::<Vec<_>>(), [2.25, 3.25, 4.25, 5.25]);
    let mut observed = reads.borrow().clone();
    observed.sort_unstable();
    assert_eq!(observed, BASKETS);
    gated.set(false);
    let error = tree.prepare_members(&root, &[&[b"fP.fX"]]).err().unwrap();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    assert!(error.read_context.unwrap().entries.is_none());
    let file2 = open(INPUT);
    let keys2 = file2.key_catalog();
    let tree2 = file2
        .open_tree(&keys2.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(
        tree2
            .prepare_members(&root, &[&[b"fE"]])
            .err()
            .unwrap()
            .kind,
        ErrorKind::InvalidHandle
    );
}

struct Energy;

impl EventMapping for Energy {
    type Binding = (FieldHandle, Option<FieldHandle>, FieldHandle);
    type Columns<'b> = (SequenceColumns<'b>, FieldHandle);
    type View<'b> = (SequenceView<'b>, FieldHandle);

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        let elements = (field.shape() == Some(Shape::Record)).then(|| child(field, b"elements"));
        let energy = child(elements.as_ref().unwrap_or(field), b"fE");
        Ok((field.clone(), elements, energy))
    }
    fn bind_batch<'b>(
        (root, elements, energy): &Self::Binding,
        batch: &'b EventBatch,
    ) -> Result<Self::Columns<'b>, Error> {
        let root = batch.column(root)?;
        let contents = match elements {
            Some(field) => root.as_record()?.column(field)?.as_sequence()?,
            None => root.as_sequence()?,
        };
        Ok((contents, energy.clone()))
    }
    fn view<'b>((column, energy): &Self::Columns<'b>, row: usize) -> Self::View<'b> {
        (column.row(row).unwrap(), energy.clone())
    }
}

struct Bins;

impl EventMapping for Bins {
    type Binding = (FieldHandle, FieldHandle);
    type Columns<'b> = FixedArrayColumns<'b>;
    type View<'b> = &'b [u16];

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        Ok((field.clone(), child(field, b"bins")))
    }

    fn bind_batch<'b>(
        (packet, bins): &Self::Binding,
        batch: &'b EventBatch,
    ) -> Result<Self::Columns<'b>, Error> {
        batch
            .column(packet)?
            .as_record()?
            .column(bins)?
            .as_fixed_array()
    }

    fn view<'b>(columns: &Self::Columns<'b>, row: usize) -> Self::View<'b> {
        let PrimitiveSlice::U16(values) = columns.row(row).unwrap().values() else {
            unreachable!()
        };
        values
    }
}

struct PointX;

impl EventMapping for PointX {
    type Binding = (FieldHandle, FieldHandle, FieldHandle);
    type Columns<'b> = &'b [f64];
    type View<'b> = f64;

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        let point = child(field, b"point");
        let x = child(&point, b"x");
        Ok((field.clone(), point, x))
    }

    fn bind_batch<'b>(
        (event, point, x): &Self::Binding,
        batch: &'b EventBatch,
    ) -> Result<Self::Columns<'b>, Error> {
        batch
            .column(event)?
            .as_record()?
            .column(point)?
            .as_record()?
            .column(x)?
            .as_f64()
    }

    fn view<'b>(columns: &Self::Columns<'b>, row: usize) -> Self::View<'b> {
        columns[row]
    }
}

#[test]
fn projected_collections_preserve_vector_axes_and_original_clone_slots() {
    for (bytes, root_name, entry, extent, members, transport) in [
        (
            include_bytes!("fixtures/ttree_lorentz_vectors/producer.root").as_slice(),
            b"p4_zero".as_slice(),
            1,
            2,
            &[Some(14.75), Some(15.75)][..],
            DecodeTransport::Objectwise,
        ),
        (
            include_bytes!("fixtures/clones_sparse/sparse.root").as_slice(),
            b"p4s".as_slice(),
            3,
            8,
            &[
                Some(310.25),
                None,
                Some(312.25),
                None,
                None,
                None,
                None,
                None,
            ][..],
            DecodeTransport::Objectwise,
        ),
        (
            include_bytes!("fixtures/clones_memberwise/events.root").as_slice(),
            b"p4s".as_slice(),
            5,
            2,
            &[Some(510.25), Some(511.25)][..],
            DecodeTransport::Memberwise,
        ),
        (
            include_bytes!("fixtures/clones_split/events.root").as_slice(),
            b"p4s".as_slice(),
            3,
            5,
            &[
                Some(-0.0),
                Some(311.25),
                Some(312.25),
                Some(313.25),
                Some(314.25),
            ][..],
            DecodeTransport::Split,
        ),
    ] {
        let file = open(bytes);
        let keys = file.key_catalog();
        let tree = file
            .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
            .unwrap();
        let root = tree.schema().field_named(root_name).unwrap().unwrap();
        let wrapped = root.shape() != Some(Shape::Sequence);
        let paths: &[&[&[u8]]] = if wrapped {
            &[&[b"elements", b"fE"]]
        } else {
            &[&[b"fE"]]
        };
        let plan = tree.prepare_members(&root, paths).unwrap();
        assert_eq!(plan.transport(), Some(transport));
        let explanation = plan.explain();
        assert_eq!(
            explanation.decodes_enclosing_object,
            transport != DecodeTransport::Split
        );
        if transport == DecodeTransport::Split {
            assert_eq!(
                explanation
                    .branches()
                    .map(|branch| (branch.name, branch.is_count))
                    .collect::<Vec<_>>(),
                [(b"p4s".as_slice(), true), (b"p4s.fE", false)]
            );
        }
        let mapping = plan.prepare_mapping::<Energy>().unwrap();
        let batch = plan
            .reader(entry..entry + 1, 1, 4096)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap();
        let (slots, field) = batch.view_as(&mapping).unwrap().row(0).unwrap();
        let root_column = batch.column(plan.field()).unwrap();
        let dynamic = if wrapped {
            let elements = child(plan.field(), b"elements");
            let record = root_column.as_record().unwrap();
            assert_eq!(record_members(record), [b"elements".to_vec()]);
            record.column(&elements).unwrap().as_sequence().unwrap()
        } else {
            root_column.as_sequence().unwrap()
        };
        assert_eq!(dynamic.offsets(), [0, extent]);
        assert_eq!(record_members(dynamic.elements()), [b"fE".to_vec()]);
        let dynamic_slots = dynamic.row(0).unwrap();
        for (index, expected) in members.iter().enumerate() {
            let get = |view: &SequenceView<'_>| {
                if wrapped {
                    view.optional_row(index).unwrap()
                } else {
                    Some(view.row(index).unwrap())
                }
                .map(|row| row.f64(&field).unwrap().to_bits())
            };
            assert_eq!(get(&slots), expected.map(f64::to_bits));
            assert_eq!(get(&dynamic_slots), get(&slots));
        }
    }
}

#[test]
fn projects_fixed_dimensions_and_automatic_class_members() {
    let fixed = open(include_bytes!("fixtures/ttree_fixed/events.root"));
    let keys = fixed.key_catalog();
    let tree = fixed
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let packet = tree.schema().field_named(b"packet").unwrap().unwrap();
    let plan = tree.prepare_members(&packet, &[&[b"bins"]]).unwrap();
    let bins = child(plan.field(), b"bins");
    let mapping = plan.prepare_mapping::<Bins>().unwrap();
    assert_eq!(bins.dimensions(), Some([2, 2].as_slice()));
    assert_eq!(plan.explain().physical_branch, b"packet");
    let batch = plan
        .reader(8..10, 2, 128)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let record = batch.column(plan.field()).unwrap().as_record().unwrap();
    assert_eq!(record_members(record), [b"bins".to_vec()]);
    let dynamic = record.column(&bins).unwrap().as_fixed_array().unwrap();
    assert_eq!(
        dynamic.values(),
        PrimitiveSlice::U16(&[50032, 50033, 50034, 50035, 50036, 50037, 50038, 50039])
    );
    for (row, typed) in batch.view_as(&mapping).unwrap().rows().enumerate() {
        assert_eq!(
            PrimitiveSlice::U16(typed),
            dynamic.row(row).unwrap().values()
        );
    }

    let conventional = open(include_bytes!("fixtures/conventional_records/records.root"));
    let keys = conventional.key_catalog();
    let tree = conventional
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let event = tree.schema().field_named(b"record").unwrap().unwrap();
    let plan = tree
        .prepare_members(&event, &[&[b"RunBase", b"run"], &[b"point", b"x"]])
        .unwrap();
    let mapping = plan.prepare_mapping::<PointX>().unwrap();
    assert_eq!(
        plan.interpretation(),
        Some(froot::DecoderInterpretation::Conventional)
    );
    let batch = plan
        .reader(2..4, 2, 128)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let root = batch.column(plan.field()).unwrap().as_record().unwrap();
    let point = child(plan.field(), b"point");
    let x = child(&point, b"x");
    let dynamic = root
        .column(&point)
        .unwrap()
        .as_record()
        .unwrap()
        .column(&x)
        .unwrap()
        .as_f64()
        .unwrap();
    assert_eq!(dynamic, [2.25, 3.25]);
    assert!(
        batch
            .view_as(&mapping)
            .unwrap()
            .rows()
            .eq(dynamic.iter().copied())
    );
    let base = child(plan.field(), b"RunBase");
    let run = child(&base, b"run");
    assert_eq!(
        root.column(&base)
            .unwrap()
            .as_record()
            .unwrap()
            .column(&run)
            .unwrap()
            .as_i32()
            .unwrap(),
        [98, 97]
    );
}

#[test]
fn split_collection_uses_one_count_for_members_in_several_record_scopes() {
    let file = open(include_bytes!("fixtures/clones_split/events.root"));
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let root = tree.schema().field_named(b"p4s").unwrap().unwrap();
    let plan = tree
        .prepare_members(
            &root,
            &[&[b"fE"], &[b"TObject", b"fUniqueID"], &[b"fP", b"fX"]],
        )
        .unwrap();
    assert_eq!(
        plan.explain()
            .branches()
            .map(|branch| (branch.name, branch.is_count))
            .collect::<Vec<_>>(),
        [
            (b"p4s".as_slice(), true),
            (b"p4s.fUniqueID", false),
            (b"p4s.fP.fX", false),
            (b"p4s.fE", false)
        ],
    );
    let batch = plan
        .reader(3..5, 2, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let values = batch.column(plan.field()).unwrap().as_sequence().unwrap();
    assert_eq!(values.offsets(), [0, 5, 5]);
    let first = values.row(0).unwrap().row(0).unwrap();
    let base = child(plan.field(), b"TObject");
    let momentum = child(plan.field(), b"fP");
    assert_eq!(
        first
            .record(&base)
            .unwrap()
            .u32(&child(&base, b"fUniqueID"))
            .unwrap(),
        3000
    );
    assert_eq!(
        first
            .record(&momentum)
            .unwrap()
            .f64(&child(&momentum, b"fX"))
            .unwrap(),
        300.25
    );
    assert_eq!(
        first.f64(&child(plan.field(), b"fE")).unwrap().to_bits(),
        (-0.0f64).to_bits()
    );
}

#[test]
fn combines_members_with_an_ordinary_field_under_one_checked_schema() {
    let file = open(include_bytes!(
        "fixtures/ttree_lorentz_vectors/producer.root"
    ));
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let tree = file.open_tree(&key).unwrap();
    let event = tree.schema().field_named(b"event").unwrap().unwrap();
    let p4 = tree.schema().field_named(b"p4_default").unwrap().unwrap();
    let members = || tree.prepare_members(&p4, &[&[b"fE"]]).unwrap();
    assert_eq!(
        tree.combine_prepared([members(), members()])
            .err()
            .unwrap()
            .kind,
        ErrorKind::InvalidRequest
    );
    let foreign = file.open_tree(&key).unwrap();
    assert_eq!(
        foreign.combine_prepared([members()]).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    let plan = members();
    let single = plan.field().clone();
    let combined = tree
        .combine_prepared([tree.prepare(&event).unwrap(), plan])
        .unwrap();
    let output_event = combined.schema().field_named(b"event").unwrap().unwrap();
    let output_p4 = combined
        .schema()
        .field_named(b"p4_default")
        .unwrap()
        .unwrap();
    let energy = child(&output_p4, b"fE");
    let source = combined.source_field(&output_p4).unwrap();
    assert_eq!(source.name(), p4.name());
    assert!(tree.prepare(source).is_ok());
    let mapping = combined.prepare_mapping::<Energy>(&output_p4).unwrap();
    let batch = combined
        .reader(0..2, 2, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(
        batch.column(&output_event).unwrap().as_i32().unwrap(),
        [0, 1]
    );
    assert_eq!(
        batch.column(&single).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    let dynamic = batch.column(&output_p4).unwrap().as_sequence().unwrap();
    assert_eq!(dynamic.offsets(), [0, 0, 2]);
    let (row, field) = batch.view_as(&mapping).unwrap().row(1).unwrap();
    assert_eq!(row.row(1).unwrap().f64(&field).unwrap(), 15.75);
    assert_eq!(
        dynamic
            .row(1)
            .unwrap()
            .row(1)
            .unwrap()
            .f64(&energy)
            .unwrap(),
        15.75
    );
}

#[test]
fn rejects_a_required_enclosing_transport_change_before_publishing() {
    let mut bytes = include_bytes!("fixtures/clones_memberwise/events.root").to_vec();
    // The manifest locates the bypass bit in entry six of this fixture.
    bytes[3080] &= !0x10;
    let file = open(&bytes);
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let root = tree.schema().field_named(b"p4s").unwrap().unwrap();
    let plan = tree
        .prepare_members(&root, &[&[b"elements", b"fE"]])
        .unwrap();
    let mut reader = plan.reader(3..9, 3, 50_000).unwrap();
    assert_eq!(
        reader.try_next_batch().unwrap().unwrap().entry_range(),
        3..6
    );
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.read_context.as_ref().unwrap().entries, Some(6..7));
    assert_eq!(
        error.object_context().unwrap().transport,
        DecodeTransport::Memberwise
    );
    assert_eq!(reader.next_entry(), 6);
    assert!(reader.try_next_batch().unwrap().is_none());
}
