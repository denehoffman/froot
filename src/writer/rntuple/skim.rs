use crate::resources::BudgetArray;
use crate::schema::RNTupleRecord;
use crate::{
    ChoiceColumns, ChoiceValue, Column, Error, ErrorKind, FieldHandle, FieldValues, Fields,
    MemoryBudget, PrimitiveSlice, PrimitiveType, RNTupleFieldTarget, RNTupleInput,
    RNTupleVariantTag, RNTupleWriteField, RecordColumns, Reservation, ScanRow, Schema, Shape,
};
use std::{cell::RefCell, ops::Range};

/// Temporary, charged storage for the nested borrowed inputs of one declaration
/// or append. Every slice remains at a stable address until the writer call ends.
pub(in crate::writer) struct Scratch {
    memory: MemoryBudget,
    allocations: RefCell<Option<Box<Allocation>>>,
}

struct Allocation {
    storage: *mut (),
    drop_storage: unsafe fn(*mut ()),
    next: Option<Box<Allocation>>,
    _charge: Reservation,
}

impl Scratch {
    pub(in crate::writer) fn new(memory: MemoryBudget) -> Self {
        Self {
            memory,
            allocations: RefCell::new(None),
        }
    }

    fn keep<T: Copy>(&self, storage: BudgetArray<T>) -> Result<&[T], Error> {
        unsafe fn release<T>(pointer: *mut ()) {
            // SAFETY: registration pairs this function with a boxed BudgetArray<T>.
            unsafe { drop(Box::from_raw(pointer.cast::<BudgetArray<T>>())) };
        }
        let charge = self
            .memory
            .reserve((size_of::<Allocation>() + size_of::<BudgetArray<T>>()) as u64)?;
        let storage = Box::into_raw(Box::new(storage));
        // SAFETY: storage is initialized and has already reached its final owner.
        let slice: *const [T] = unsafe { (&*storage).as_slice() };
        let mut allocations = self.allocations.borrow_mut();
        *allocations = Some(Box::new(Allocation {
            storage: storage.cast(),
            drop_storage: release::<T>,
            next: allocations.take(),
            _charge: charge,
        }));
        // SAFETY: the array and its immutable slice remain allocated until
        // Scratch drops. No mutating access to the array is kept after registration.
        Ok(unsafe { &*slice })
    }

    fn copy<T: Copy>(&self, input: &[T]) -> Result<&[T], Error> {
        let Some(&first) = input.first() else {
            return Ok(&[]);
        };
        let mut data = BudgetArray::filled(&self.memory, input.len(), first, 0)?;
        data.as_mut_slice().copy_from_slice(input);
        self.keep(data)
    }

    fn one<T: Copy>(&self, value: T) -> Result<&T, Error> {
        Ok(&self.copy(&[value])?[0])
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let mut next = self.allocations.get_mut().take();
        while let Some(mut allocation) = next {
            // SAFETY: each entry owns one erased array, with its matching deleter.
            unsafe { (allocation.drop_storage)(allocation.storage) };
            next = allocation.next.take();
        }
    }
}

pub(in crate::writer) fn targets<'a>(
    scratch: &'a Scratch,
    schema: &Schema,
) -> Result<&'a [RNTupleWriteField<'a>], Error> {
    if schema.is_empty() {
        return Err(Error::codec(
            ErrorKind::Unsupported,
            "RNTuple schema has no writable fields",
        ));
    }
    target_fields(scratch, schema.fields(), false, 0)
}

fn target_fields(
    scratch: &Scratch,
    fields: Fields,
    typed: bool,
    depth: usize,
) -> Result<&[RNTupleWriteField<'_>], Error> {
    let mut result = BudgetArray::filled(
        &scratch.memory,
        fields.len(),
        RNTupleWriteField::Bytes(b""),
        0,
    )?;
    for (slot, field) in result.as_mut_slice().iter_mut().zip(fields) {
        *slot = target(scratch, &field, typed, depth)?;
    }
    scratch.keep(result)
}

fn target<'a>(
    scratch: &'a Scratch,
    field: &FieldHandle,
    typed: bool,
    depth: usize,
) -> Result<RNTupleWriteField<'a>, Error> {
    let bad = || {
        Error::codec(
            ErrorKind::Unsupported,
            "unsupported native RNTuple skim field",
        )
        .with_field_name(field.name())
    };
    if depth > 64 || !std::str::from_utf8(field.name()).is_ok_and(crate::rntuple::valid_name) {
        return Err(bad());
    }
    let name = scratch.copy(field.name())?;
    Ok(match field.shape() {
        Some(Shape::Primitive(primitive)) => native(name, primitive, &[]),
        Some(Shape::FixedArray(primitive)) => native(
            name,
            primitive,
            scratch.copy(field.dimensions().ok_or_else(bad)?)?,
        ),
        Some(Shape::Bytes) => RNTupleWriteField::Bytes(name),
        Some(Shape::Record) => {
            let children = field.children().ok_or_else(bad)?;
            if field.rntuple_record() == RNTupleRecord::Pair && pair(children.clone()) {
                let members = target_fields(scratch, children, true, depth + 1)?;
                RNTupleWriteField::Pair {
                    name,
                    first: &members[0],
                    second: &members[1],
                }
            } else if !typed
                && children.len() > 0
                && field.rntuple_record() == RNTupleRecord::Untyped
                && field.metadata_classes().len() == 0
            {
                let fields = target_fields(scratch, children, false, depth + 1)?;
                RNTupleWriteField::Record { name, fields }
            } else {
                return Err(bad());
            }
        }
        Some(Shape::Sequence) => {
            let element = if let Some(kind) = field.sequence_primitive() {
                native(
                    b"_0",
                    kind,
                    scratch.copy(field.inner_dimensions().ok_or_else(bad)?)?,
                )
            } else {
                let mut children = field.children().ok_or_else(bad)?;
                if field.rntuple_record() == RNTupleRecord::Pair && pair(children.clone()) {
                    let members = target_fields(scratch, children, true, depth + 1)?;
                    RNTupleWriteField::Pair {
                        name: b"_0",
                        first: &members[0],
                        second: &members[1],
                    }
                } else if field.rntuple_record() == RNTupleRecord::Untyped && children.len() == 1 {
                    let element = children.next().expect("one collection element");
                    if element.name() != b"_0" {
                        return Err(bad());
                    }
                    target(scratch, &element, true, depth + 1)?
                } else {
                    return Err(bad());
                }
            };
            RNTupleWriteField::Sequence {
                name,
                element: scratch.one(element)?,
            }
        }
        Some(Shape::Optional) => {
            let mut children = field.children().ok_or_else(bad)?;
            if children.len() != 1 {
                return Err(bad());
            }
            let child = children.next().expect("one optional child");
            RNTupleWriteField::Optional {
                name,
                value: scratch.one(target(scratch, &child, true, depth + 1)?)?,
            }
        }
        Some(Shape::Variant) => {
            let children = field.children().ok_or_else(bad)?;
            if children.len() == 0
                || children.len() > crate::rntuple::MAX_VARIANT_CASES
                || children.clone().enumerate().any(|(index, child)| {
                    child.name() != crate::rntuple::variant_child_name(index, &mut [0; 4])
                })
            {
                return Err(bad());
            }
            RNTupleWriteField::Variant {
                name,
                alternatives: target_fields(scratch, children, true, depth + 1)?,
            }
        }
        None => return Err(bad()),
    })
}

fn native<'a>(
    name: &'a [u8],
    primitive: PrimitiveType,
    dimensions: &'a [usize],
) -> RNTupleWriteField<'a> {
    RNTupleWriteField::Native(RNTupleFieldTarget {
        name,
        primitive,
        dimensions,
    })
}

fn pair(mut fields: Fields) -> bool {
    fields.len() == 2
        && fields.next().is_some_and(|field| field.name() == b"_0")
        && fields.next().is_some_and(|field| field.name() == b"_1")
}

pub(in crate::writer) fn row_inputs<'a>(
    scratch: &'a Scratch,
    target: &Schema,
    row: &'a ScanRow,
) -> Result<&'a [RNTupleInput<'a>], Error> {
    if row.schema().len() != target.len() {
        return Err(Error::codec(
            ErrorKind::InvalidRequest,
            "incomplete or incompatible RNTuple row",
        ));
    }
    let mut inputs =
        BudgetArray::filled(&scratch.memory, target.len(), RNTupleInput::Bytes(&[]), 0)?;
    for (slot, expected) in inputs.as_mut_slice().iter_mut().zip(target.fields()) {
        let incompatible = || {
            Error::codec(
                ErrorKind::InvalidRequest,
                "row does not satisfy the RNTuple schema",
            )
            .with_field_name(expected.name())
        };
        let source = row
            .schema()
            .field_named(expected.name())?
            .ok_or_else(incompatible)?;
        if !same_layout(&source, &expected) {
            return Err(incompatible());
        }
        let (column, index) = row.column_at(&source)?;
        *slot = input(scratch, &source, Some(column), index..index + 1)?;
    }
    scratch.keep(inputs)
}

fn same_layout(left: &FieldHandle, right: &FieldHandle) -> bool {
    left.name() == right.name()
        && left.shape() == right.shape()
        && left.dimensions() == right.dimensions()
        && left.sequence_primitive() == right.sequence_primitive()
        && left.inner_dimensions() == right.inner_dimensions()
        && match (left.children(), right.children()) {
            (None, None) => true,
            (Some(left), Some(right)) => {
                left.len() == right.len() && left.zip(right).all(|(l, r)| same_layout(&l, &r))
            }
            _ => false,
        }
}

fn input<'a>(
    scratch: &'a Scratch,
    field: &FieldHandle,
    column: Option<Column<'a>>,
    rows: Range<usize>,
) -> Result<RNTupleInput<'a>, Error> {
    debug_assert!(column.is_some() || rows.is_empty());
    let bad = || {
        Error::codec(ErrorKind::InvalidRequest, "invalid RNTuple skim input")
            .with_field_name(field.name())
    };
    Ok(match field.shape().ok_or_else(bad)? {
        Shape::Primitive(kind) => {
            let values = column
                .map(|column| column.as_primitive())
                .transpose()?
                .unwrap_or_else(|| empty(kind));
            RNTupleInput::Native(FieldValues::Scalar(values.range(rows)))
        }
        Shape::FixedArray(kind) => {
            let arrays = column.map(|column| column.as_fixed_array()).transpose()?;
            let dimensions = match arrays {
                Some(arrays) => arrays.dimensions(),
                None => scratch.copy(field.dimensions().ok_or_else(bad)?)?,
            };
            let width = dimensions.iter().product::<usize>();
            let values = arrays.map_or_else(|| empty(kind), |arrays| arrays.values());
            RNTupleInput::Native(FieldValues::FixedArray {
                dimensions,
                values: values.range(rows.start * width..rows.end * width),
            })
        }
        Shape::Bytes => {
            let mut values = BudgetArray::filled(&scratch.memory, rows.len(), &[][..], 0)?;
            if let Some(column) = column {
                let column = column.as_bytes()?;
                for (slot, row) in values.as_mut_slice().iter_mut().zip(rows) {
                    *slot = column.row(row)?;
                }
            }
            RNTupleInput::Bytes(scratch.keep(values)?)
        }
        Shape::Record => {
            let columns = column.map(|column| column.as_record()).transpose()?;
            RNTupleInput::Record(record_inputs(
                scratch,
                field.children().ok_or_else(bad)?,
                columns,
                rows,
            )?)
        }
        Shape::Sequence => {
            let (offsets, elements) = if let Some(kind) = field.sequence_primitive() {
                let sequence = column
                    .map(|column| column.as_primitive_sequence())
                    .transpose()?;
                let dimensions = match sequence {
                    Some(sequence) => sequence.inner_dimensions(),
                    None => scratch.copy(field.inner_dimensions().ok_or_else(bad)?)?,
                };
                let (offsets, elements) = sequence_rows(
                    scratch,
                    sequence.as_ref().map(|sequence| sequence.offsets()),
                    rows,
                )?;
                let width = dimensions.iter().product::<usize>();
                let values = sequence.map_or_else(|| empty(kind), |sequence| sequence.values());
                let values = values.range(elements.start * width..elements.end * width);
                let values = if dimensions.is_empty() {
                    FieldValues::Scalar(values)
                } else {
                    FieldValues::FixedArray { dimensions, values }
                };
                (offsets, RNTupleInput::Native(values))
            } else {
                let sequence = column.map(|column| column.as_sequence()).transpose()?;
                let (offsets, elements) = sequence_rows(
                    scratch,
                    sequence.as_ref().map(|sequence| sequence.offsets()),
                    rows,
                )?;
                let mut children = field.children().ok_or_else(bad)?;
                let columns = sequence.map(|sequence| sequence.elements());
                let values = if children.len() == 1 {
                    let child = children.next().expect("one sequence element");
                    input(
                        scratch,
                        &child,
                        columns.map(|columns| columns.column(&child)).transpose()?,
                        elements,
                    )?
                } else {
                    RNTupleInput::Record(record_inputs(scratch, children, columns, elements)?)
                };
                (offsets, values)
            };
            RNTupleInput::Sequence {
                offsets,
                elements: scratch.one(elements)?,
            }
        }
        Shape::Optional => {
            let columns = column.map(|column| column.as_optional()).transpose()?;
            let child = field
                .children()
                .and_then(|mut children| children.next())
                .ok_or_else(bad)?;
            let mut offsets = BudgetArray::filled(&scratch.memory, rows.len() + 1, 0usize, 0)?;
            let mut extent = CaseExtent::default();
            if let Some(columns) = columns {
                for (offset, row) in offsets.as_mut_slice()[1..].iter_mut().zip(rows) {
                    if let ChoiceValue::Present { index, .. } = columns.row(row)? {
                        extent.include(index)?;
                    }
                    *offset = extent.len;
                }
            }
            let child_column = columns
                .map(|columns| columns.case_column(0))
                .transpose()?
                .flatten();
            RNTupleInput::Optional {
                offsets: scratch.keep(offsets)?,
                values: scratch.one(input(scratch, &child, child_column, extent.range())?)?,
            }
        }
        Shape::Variant => {
            let columns = column.map(|column| column.as_variant()).transpose()?;
            variant_input(scratch, field.children().ok_or_else(bad)?, columns, rows)?
        }
    })
}

fn record_inputs<'a>(
    scratch: &'a Scratch,
    children: Fields,
    columns: Option<RecordColumns<'a>>,
    rows: Range<usize>,
) -> Result<&'a [RNTupleInput<'a>], Error> {
    let mut fields =
        BudgetArray::filled(&scratch.memory, children.len(), RNTupleInput::Bytes(&[]), 0)?;
    for (slot, child) in fields.as_mut_slice().iter_mut().zip(children) {
        let column = columns.map(|columns| columns.column(&child)).transpose()?;
        *slot = input(scratch, &child, column, rows.clone())?;
    }
    scratch.keep(fields)
}

fn sequence_rows<'a>(
    scratch: &'a Scratch,
    offsets: Option<&[usize]>,
    rows: Range<usize>,
) -> Result<(&'a [usize], Range<usize>), Error> {
    let Some(offsets) = offsets else {
        return Ok((&[0], 0..0));
    };
    let selected = &offsets[rows.start..=rows.end];
    let start = selected[0];
    let end = selected[selected.len() - 1];
    let mut rebased = BudgetArray::filled(&scratch.memory, selected.len(), 0usize, 0)?;
    for (slot, &offset) in rebased.as_mut_slice().iter_mut().zip(selected) {
        *slot = offset - start;
    }
    Ok((scratch.keep(rebased)?, start..end))
}

#[derive(Clone, Copy, Default)]
struct CaseExtent {
    start: usize,
    len: usize,
}

impl CaseExtent {
    fn include(&mut self, index: usize) -> Result<usize, Error> {
        if self.len == 0 {
            self.start = index;
        }
        if self.start.checked_add(self.len) != Some(index) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "noncontiguous RNTuple choice values",
            ));
        }
        let index = self.len;
        self.len += 1;
        Ok(index)
    }

    fn range(self) -> Range<usize> {
        self.start..self.start + self.len
    }
}

fn variant_input<'a>(
    scratch: &'a Scratch,
    children: Fields,
    columns: Option<ChoiceColumns<'a>>,
    rows: Range<usize>,
) -> Result<RNTupleInput<'a>, Error> {
    let mut extents =
        BudgetArray::filled(&scratch.memory, children.len(), CaseExtent::default(), 0)?;
    let mut switches =
        BudgetArray::filled(&scratch.memory, rows.len(), RNTupleVariantTag::Valueless, 0)?;
    if let Some(columns) = columns {
        for (slot, row) in switches.as_mut_slice().iter_mut().zip(rows) {
            if let ChoiceValue::Present {
                alternative, index, ..
            } = columns.row(row)?
            {
                *slot = RNTupleVariantTag::Present {
                    alternative,
                    index: extents.as_mut_slice()[alternative].include(index)?,
                };
            }
        }
    }
    let mut alternatives =
        BudgetArray::filled(&scratch.memory, children.len(), RNTupleInput::Bytes(&[]), 0)?;
    for (case, ((child, extent), slot)) in children
        .zip(extents.as_slice())
        .zip(alternatives.as_mut_slice())
        .enumerate()
    {
        let column = columns
            .map(|columns| columns.case_column(case))
            .transpose()?
            .flatten();
        *slot = input(scratch, &child, column, extent.range())?;
    }
    Ok(RNTupleInput::Variant {
        switches: scratch.keep(switches)?,
        alternatives: scratch.keep(alternatives)?,
    })
}

fn empty(kind: PrimitiveType) -> PrimitiveSlice<'static> {
    match kind {
        PrimitiveType::Bool => PrimitiveSlice::Bool(&[]),
        PrimitiveType::I8 => PrimitiveSlice::I8(&[]),
        PrimitiveType::U8 => PrimitiveSlice::U8(&[]),
        PrimitiveType::I16 => PrimitiveSlice::I16(&[]),
        PrimitiveType::U16 => PrimitiveSlice::U16(&[]),
        PrimitiveType::I32 => PrimitiveSlice::I32(&[]),
        PrimitiveType::U32 => PrimitiveSlice::U32(&[]),
        PrimitiveType::I64 => PrimitiveSlice::I64(&[]),
        PrimitiveType::U64 => PrimitiveSlice::U64(&[]),
        PrimitiveType::F32 => PrimitiveSlice::F32(&[]),
        PrimitiveType::F64 => PrimitiveSlice::F64(&[]),
    }
}
