use froot::io::MemorySource;
use froot::{
    Error, ErrorKind, EventBatch, EventMapping, FieldHandle, PrimitiveType, ReadOptions, RootFile,
    Shape,
};
use std::rc::Rc;

const I32_EVENTS: &[u8] = include_bytes!("fixtures/ttree_i32/events.root");
const PHYSICS_EVENTS: &[u8] = include_bytes!("fixtures/physics_events/events.root");

// Integration tests compile as an external consumer, with no private storage access.
struct I32Mapping;
struct I32Binding {
    field: FieldHandle,
    _sequential: Rc<()>,
}
impl EventMapping for I32Mapping {
    type Binding = I32Binding;
    type Columns<'batch> = &'batch [i32];
    type View<'batch> = &'batch i32;

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        if field.shape() != Some(Shape::Primitive(PrimitiveType::I32)) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "mapping requires i32",
            ));
        }
        Ok(I32Binding {
            field: field.clone(),
            _sequential: Rc::new(()),
        })
    }
    fn bind_batch<'batch>(
        binding: &Self::Binding,
        batch: &'batch EventBatch,
    ) -> Result<Self::Columns<'batch>, Error> {
        batch.column(&binding.field)?.as_i32()
    }
    fn view<'batch>(columns: &Self::Columns<'batch>, row: usize) -> Self::View<'batch> {
        &columns[row]
    }
}

#[test]
fn manual_primitive_rows_and_bulk_views_borrow_the_same_retained_batch() {
    let file = RootFile::from_source(
        MemorySource::new(I32_EVENTS),
        ReadOptions::with_budget(200_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mapping = plan.prepare_mapping::<I32Mapping>().unwrap();
    let mut reader = plan.reader(2..9, 6, 24).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    let retained = {
        let typed = first.view_as(&mapping).unwrap();
        let dynamic = first.column(&field).unwrap().as_i32().unwrap();
        assert_eq!(typed.len(), 6);
        assert!(!typed.is_empty());
        assert_eq!(typed.entry_range(), 2..8);
        assert_eq!(*typed.columns(), &[1, i32::MIN, i32::MAX, 42, -42, 100]);
        assert_eq!(typed.columns().as_ptr(), dynamic.as_ptr());
        assert_eq!(
            dynamic.as_ptr().align_offset(std::mem::align_of::<i32>()),
            0
        );
        assert_eq!(*typed.row(1).unwrap(), i32::MIN);
        assert_eq!(typed.row(6).unwrap_err().kind, ErrorKind::InvalidRequest);
        let mut rows = typed.rows();
        assert_eq!(rows.len(), 6);
        let retained = rows.next().unwrap();
        assert_eq!(rows.len(), 5);
        assert_eq!(
            rows.copied().collect::<Vec<_>>(),
            vec![i32::MIN, i32::MAX, 42, -42, 100]
        );
        retained
    };
    let second = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(
        second
            .view_as(&mapping)
            .unwrap()
            .rows()
            .copied()
            .collect::<Vec<_>>(),
        vec![-100]
    );
    assert!(reader.try_next_batch().unwrap().is_none());
    drop(reader);
    drop(mapping);
    drop(plan);
    drop(tree);
    drop(keys);
    drop(file);
    assert_eq!(*retained, 1);
}

struct FourVectorMapping;
struct FourVectorBinding {
    field: FieldHandle,
    momentum: FieldHandle,
    energy: FieldHandle,
    axes: [FieldHandle; 3],
}
struct FourVectorColumns<'batch> {
    axes: [&'batch [f64]; 3],
    energy: &'batch [f64],
}
struct FourVectorView<'batch> {
    axes: [&'batch f64; 3],
    energy: &'batch f64,
}
fn member(field: &FieldHandle, name: &[u8], shape: Shape) -> Result<FieldHandle, Error> {
    let child = field
        .children()
        .and_then(|mut fields| fields.find(|child| child.name() == name))
        .ok_or_else(|| Error::codec(ErrorKind::InvalidRequest, "mapping missing member"))?;
    if child.shape() != Some(shape) {
        return Err(Error::codec(
            ErrorKind::InvalidRequest,
            "mapping member shape mismatch",
        ));
    }
    Ok(child)
}
impl EventMapping for FourVectorMapping {
    type Binding = FourVectorBinding;
    type Columns<'batch> = FourVectorColumns<'batch>;
    type View<'batch> = FourVectorView<'batch>;

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        let momentum = member(field, b"fP", Shape::Record)?;
        let f64_shape = Shape::Primitive(PrimitiveType::F64);
        Ok(FourVectorBinding {
            field: field.clone(),
            energy: member(field, b"fE", f64_shape)?,
            axes: [
                member(&momentum, b"fX", f64_shape)?,
                member(&momentum, b"fY", f64_shape)?,
                member(&momentum, b"fZ", f64_shape)?,
            ],
            momentum,
        })
    }
    fn bind_batch<'batch>(
        binding: &Self::Binding,
        batch: &'batch EventBatch,
    ) -> Result<Self::Columns<'batch>, Error> {
        let record = batch.column(&binding.field)?.as_record()?;
        let momentum = record.column(&binding.momentum)?.as_record()?;
        Ok(FourVectorColumns {
            energy: record.column(&binding.energy)?.as_f64()?,
            axes: [
                momentum.column(&binding.axes[0])?.as_f64()?,
                momentum.column(&binding.axes[1])?.as_f64()?,
                momentum.column(&binding.axes[2])?.as_f64()?,
            ],
        })
    }
    fn view<'batch>(columns: &Self::Columns<'batch>, row: usize) -> Self::View<'batch> {
        FourVectorView {
            axes: columns.axes.map(|axis| &axis[row]),
            energy: &columns.energy[row],
        }
    }
}

#[test]
fn nested_physics_mapping_agrees_with_dynamic_columns_across_partitions() {
    let file = RootFile::from_source(
        MemorySource::new(PHYSICS_EVENTS),
        ReadOptions::with_budget(200_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"p4").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mapping = plan.prepare_mapping::<FourVectorMapping>().unwrap();
    let budget = file.memory_budget();
    for cap in [1, 6, 19] {
        let mut reader = plan.reader(0..19, cap, 10_000).unwrap();
        let mut seen = 0;
        for result in reader.batches() {
            let batch = result.unwrap();
            let before = budget.snapshot().retained_bytes;
            let typed = batch.view_as(&mapping).unwrap();
            assert_eq!(budget.snapshot().retained_bytes, before);
            let dynamic = batch.column(plan.field()).unwrap().as_record().unwrap();
            let energy = dynamic.field_named(b"fE").unwrap().unwrap();
            let energies = dynamic.column(&energy).unwrap().as_f64().unwrap();
            assert_eq!(typed.columns().energy.as_ptr(), energies.as_ptr());
            assert_eq!(
                energies.as_ptr().align_offset(std::mem::align_of::<f64>()),
                0
            );
            for (row, value) in typed.rows().enumerate() {
                let entry = batch.entry_at(row).unwrap() as f64;
                assert_eq!(value.energy.to_bits(), energies[row].to_bits());
                assert_eq!(*value.energy, entry + 10.5);
                assert_eq!(
                    value.axes.map(|axis| *axis),
                    [entry + 0.25, -entry - 0.5, entry + 0.75]
                );
                seen += 1;
            }
        }
        assert_eq!(seen, 19);
    }
    let mut reader = plan.reader(3..4, 1, 1000).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    let retained = batch.view_as(&mapping).unwrap().row(0).unwrap();
    drop(mapping);
    drop(reader);
    drop(plan);
    drop(tree);
    drop(keys);
    drop(file);
    assert_eq!(*retained.energy, 13.5);
    assert_eq!(retained.axes.map(|axis| *axis), [3.25, -3.5, 3.75]);
}

#[test]
fn incompatible_preparation_and_foreign_batch_binding_fail_without_changing_values() {
    let file = RootFile::from_source(
        MemorySource::new(PHYSICS_EVENTS),
        ReadOptions::with_budget(200_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let p4 = tree.schema().field_named(b"p4").unwrap().unwrap();
    let plan = tree.prepare(&p4).unwrap();
    let error = plan.prepare_mapping::<I32Mapping>().err().unwrap();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    assert_eq!(error.context, "mapping requires i32");
    assert_eq!(
        error.read_context.unwrap().dataset_key_offset,
        keys.key_latest(b"events").unwrap().unwrap().offset()
    );
    let mapping = plan.prepare_mapping::<FourVectorMapping>().unwrap();
    let batch = plan
        .reader(0..2, 2, 1000)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();

    // An independent plan has the same logical names/shapes but a foreign identity.
    let other_plan = tree.prepare(&p4).unwrap();
    let foreign = other_plan.prepare_mapping::<FourVectorMapping>().unwrap();
    assert_eq!(
        batch.view_as(&foreign).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );

    let v3 = tree.schema().field_named(b"v3").unwrap().unwrap();
    let vector_plan = tree.prepare(&v3).unwrap();
    assert_eq!(
        vector_plan
            .prepare_mapping::<FourVectorMapping>()
            .err()
            .unwrap()
            .kind,
        ErrorKind::InvalidRequest
    );
    let vector_batch = vector_plan
        .reader(0..1, 1, 1000)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(
        vector_batch.view_as(&mapping).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
    assert_eq!(
        *batch.view_as(&mapping).unwrap().row(0).unwrap().energy,
        10.5
    );
    assert_eq!(
        batch
            .row(1)
            .unwrap()
            .record(plan.field())
            .unwrap()
            .f64(&member(plan.field(), b"fE", Shape::Primitive(PrimitiveType::F64)).unwrap())
            .unwrap(),
        11.5
    );
}

struct NonNegativeMapping;
impl EventMapping for NonNegativeMapping {
    type Binding = I32Binding;
    type Columns<'batch> = &'batch [i32];
    type View<'batch> = &'batch i32;
    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        I32Mapping::bind(field)
    }
    fn bind_batch<'batch>(
        binding: &Self::Binding,
        batch: &'batch EventBatch,
    ) -> Result<Self::Columns<'batch>, Error> {
        let values = I32Mapping::bind_batch(binding, batch)?;
        if values.iter().any(|&value| value < 0) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "mapping requires nonnegative values",
            ));
        }
        Ok(values)
    }
    fn view<'batch>(columns: &Self::Columns<'batch>, row: usize) -> Self::View<'batch> {
        &columns[row]
    }
}

#[test]
fn value_validation_rejects_the_entire_typed_binding_and_keeps_dynamic_data_usable() {
    let open = || {
        RootFile::from_source(
            MemorySource::new(I32_EVENTS),
            ReadOptions::with_budget(200_000).unwrap(),
        )
        .unwrap()
    };
    let file = open();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_at(0).unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mapping = plan.prepare_mapping::<NonNegativeMapping>().unwrap();
    let regular = plan.prepare_mapping::<I32Mapping>().unwrap();
    let batch = plan
        .reader(2..4, 2, 24)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let before = file.accounting().retained_bytes;
    let error = batch.view_as(&mapping).err().unwrap();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    assert_eq!(error.context, "mapping requires nonnegative values");
    let context = error.read_context.unwrap();
    assert_eq!(context.entries, Some(2..4));
    assert_eq!(context.field_index, Some(0));
    assert_eq!(
        context.dataset_key_offset,
        keys.key_latest(b"events").unwrap().unwrap().offset()
    );
    assert_eq!(context.accounting, file.accounting());
    assert_eq!(file.accounting().retained_bytes, before);
    assert_eq!(
        batch.column(&field).unwrap().as_i32().unwrap(),
        &[1, i32::MIN]
    );
    assert_eq!(
        batch
            .view_as(&regular)
            .unwrap()
            .rows()
            .copied()
            .collect::<Vec<_>>(),
        vec![1, i32::MIN]
    );
    let valid = plan
        .reader(5..6, 1, 24)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(*valid.view_as(&mapping).unwrap().row(0).unwrap(), 42);

    let foreign_file = open();
    let foreign_keys = foreign_file.key_catalog();
    let foreign_tree = foreign_file
        .open_tree(&foreign_keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let foreign_plan = foreign_tree
        .prepare(&foreign_tree.schema().field_at(0).unwrap())
        .unwrap();
    let foreign_mapping = foreign_plan.prepare_mapping::<I32Mapping>().unwrap();
    assert_eq!(
        batch.view_as(&foreign_mapping).err().unwrap().kind,
        ErrorKind::InvalidHandle
    );
}
