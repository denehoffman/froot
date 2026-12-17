use super::choice::{ChoiceColumns, ChoiceStorage};
use super::*;
use crate::batch::primitive_sequence::PrimitiveSequenceStorage;
use crate::{BudgetBuffer, Shape};
use std::ops::Range;

pub(super) enum VariableColumn {
    Bytes {
        offsets: BudgetArray<usize>,
        bytes: BudgetBuffer,
        used: usize,
    },
    PrimitiveSequence(PrimitiveSequenceStorage),
    Choice(ChoiceStorage),
    Sequence {
        offsets: BudgetArray<usize>,
        elements: Box<RecordStorage>,
        node: usize,
        source: Option<SourceClass>,
        _control: Reservation,
    },
}
pub(super) struct VariableColumns {
    columns: BudgetArray<Option<VariableColumn>>,
    // Working: 0 unassigned, 1 absent, 2 present. Published: 0 absent, 1 present.
    validity: Option<BudgetBuffer>,
    _control: Reservation,
}

/// Reusable storage for the single byte field of a prepared string encoder.
pub(crate) struct SingleBytesRow {
    schema: Schema,
    field: usize,
    storage: RecordStorage,
}

impl SingleBytesRow {
    pub(crate) fn new(
        budget: &MemoryBudget,
        schema: &Schema,
        capacity: usize,
    ) -> Result<Self, Error> {
        let field = schema
            .single_bytes()
            .ok_or_else(|| invalid("encoder requires structured string input"))?;
        let mut storage = RecordStorage::new(budget, schema, 1)?;
        RecordBuilder::for_row(schema, &mut storage, 0).set_bytes(field.name(), &[])?;
        super::validate(&mut storage)?;
        let mut row = Self {
            schema: schema.clone(),
            field: field.index,
            storage,
        };
        let VariableColumn::Bytes { bytes, .. } = row.column() else {
            unreachable!("prepared byte field")
        };
        bytes.resize(capacity)?;
        Ok(row)
    }

    fn column(&mut self) -> &mut VariableColumn {
        self.storage
            .variables
            .as_mut()
            .expect("prepared variable storage")
            .columns
            .as_mut_slice()[self.field]
            .as_mut()
            .expect("prepared byte field")
    }

    pub(crate) fn set(&mut self, value: &[u8]) -> RecordView<'_> {
        let VariableColumn::Bytes {
            offsets,
            bytes,
            used,
        } = self.column()
        else {
            unreachable!("prepared byte field")
        };
        bytes.as_mut_slice()[..value.len()].copy_from_slice(value);
        *used = value.len();
        offsets.as_mut_slice()[1] = *used;
        RecordColumns::new_at(&self.schema, &self.storage, 0, 0)
            .row(0)
            .expect("prepared byte row")
    }
}

pub(super) fn columns(
    budget: &MemoryBudget,
    schema: &Schema,
    node: usize,
    rows: usize,
    active: impl Fn(usize) -> bool,
) -> Result<Option<Box<VariableColumns>>, Error> {
    let variable = (0..schema.field_count()).any(|index| {
        active(index)
            && matches!(
                schema.shape_at(index),
                Some(Shape::Bytes | Shape::Sequence | Shape::Optional | Shape::Variant)
            )
    });
    if !variable && !schema.optional_node(node) {
        return Ok(None);
    }
    let control = budget.reserve(std::mem::size_of::<VariableColumns>() as u64)?;
    let mut result =
        BudgetArray::empty_slots(budget, if variable { schema.field_count() } else { 0 })?;
    let count = rows
        .checked_add(1)
        .ok_or_else(|| invalid("variable offsets overflow"))?;
    for index in 0..result.as_slice().len() {
        if !active(index) {
            continue;
        }
        let value = match schema.shape_at(index) {
            Some(Shape::Bytes) => VariableColumn::Bytes {
                offsets: BudgetArray::filled(budget, count, 0usize, 0)?,
                bytes: budget.allocate_buffer(0)?,
                used: 0,
            },
            Some(Shape::Sequence) if schema.seq_storage(index).is_some() => {
                let (kind, elements) = schema
                    .seq_storage(index)
                    .expect("qualified primitive sequence");
                VariableColumn::PrimitiveSequence(PrimitiveSequenceStorage::new(
                    budget, kind, elements, rows,
                )?)
            }
            Some(Shape::Sequence) => {
                let node = schema.child(index).ok_or_else(|| {
                    Error::codec(
                        ErrorKind::Unsupported,
                        "primitive sequence record construction",
                    )
                })?;
                let control = budget.reserve(std::mem::size_of::<RecordStorage>() as u64)?;
                VariableColumn::Sequence {
                    offsets: BudgetArray::filled(budget, count, 0usize, 0)?,
                    elements: Box::new(RecordStorage::new_node(budget, schema, node, 0)?),
                    node,
                    source: None,
                    _control: control,
                }
            }
            _ => continue,
        };
        result.as_mut_slice()[index] = Some(value);
    }
    Ok(Some(Box::new(VariableColumns {
        columns: result,
        validity: if schema.optional_node(node) {
            Some(budget.allocate_buffer(rows)?)
        } else {
            None
        },
        _control: control,
    })))
}
impl VariableColumn {
    pub(super) fn validate_row(&self, row: usize) -> Result<(), Error> {
        match self {
            Self::Bytes { offsets, used, .. } => {
                if offsets.as_slice()[row] > offsets.as_slice()[row + 1]
                    || offsets.as_slice()[row + 1] > *used
                {
                    return Err(invalid("invalid byte offsets"));
                }
            }
            Self::PrimitiveSequence(values) => values.validate_row(row)?,
            Self::Choice(values) => values.validate_row(row)?,
            Self::Sequence {
                offsets, elements, ..
            } => {
                let start = offsets.as_slice()[row];
                let end = offsets.as_slice()[row + 1];
                if start > end || end > elements.rows {
                    return Err(invalid("invalid sequence offsets"));
                }
                for row in start..end {
                    elements.validate_row(row)?;
                }
            }
        }
        Ok(())
    }
    pub(super) fn finish(&mut self) -> Result<(), Error> {
        match self {
            Self::Sequence { elements, .. } => super::validate(elements)?,
            Self::Choice(values) => values.finish()?,
            _ => (),
        }
        Ok(())
    }
}
impl RecordStorage {
    pub(super) fn retain_variable_members(
        &mut self,
        budget: &MemoryBudget,
        schema: &Schema,
        sources: &[usize],
    ) -> Result<(), Error> {
        let Some(variables) = &mut self.variables else {
            return Ok(());
        };
        if variables.columns.as_slice().is_empty() {
            return Ok(());
        }
        let mut selected = BudgetArray::empty_slots(budget, sources.len())?;
        for (index, (target, &source)) in
            selected.as_mut_slice().iter_mut().zip(sources).enumerate()
        {
            let mut value = variables.columns.as_mut_slice()[source].take();
            match &mut value {
                Some(VariableColumn::Sequence { elements, node, .. }) => {
                    *node = schema.child(index).expect("selected sequence node");
                    elements.retain_members(schema, sources)?;
                }
                Some(VariableColumn::Choice(choice)) => {
                    for child in choice.cases.as_mut_slice().iter_mut().flatten() {
                        child.retain_members(schema, sources)?;
                    }
                }
                _ => (),
            }
            *target = value;
        }
        variables.columns = selected;
        Ok(())
    }

    pub(crate) fn replace_choice(&mut self, field: usize, choice: ChoiceStorage) {
        self.variables_mut()[field] = Some(VariableColumn::Choice(choice));
        self.mark_column(field);
    }
    pub(crate) fn replace_primitive_sequence(
        &mut self,
        field: usize,
        offsets: BudgetArray<usize>,
        output: PrimitiveColumn,
        width: usize,
    ) {
        self.variables_mut()[field] = Some(VariableColumn::PrimitiveSequence(
            PrimitiveSequenceStorage::from_parts(offsets, output, width),
        ));
        self.mark_column(field);
    }
    pub(crate) fn replace_sequence(
        &mut self,
        field: usize,
        offsets: BudgetArray<usize>,
        storage: RecordStorage,
    ) {
        let Some(VariableColumn::Sequence {
            offsets: saved,
            elements,
            ..
        }) = &mut self.variables_mut()[field]
        else {
            unreachable!("bound structural sequence");
        };
        *saved = offsets;
        **elements = storage;
        self.mark_column(field);
    }

    pub(crate) fn replace_bytes(
        &mut self,
        field: usize,
        offsets: BudgetArray<usize>,
        bytes: BudgetBuffer,
    ) {
        let used = bytes.len();
        self.variables_mut()[field] = Some(VariableColumn::Bytes {
            offsets,
            bytes,
            used,
        });
        self.mark_column(field);
    }

    pub(super) fn validity(&self) -> Option<&[u8]> {
        let flags = self.variables.as_ref()?.validity.as_ref()?;
        Some(&flags.as_slice()[..self.rows])
    }
    pub(super) fn validity_mut(&mut self) -> Option<&mut [u8]> {
        let flags = self.variables.as_mut()?.validity.as_mut()?;
        Some(&mut flags.as_mut_slice()[..self.rows])
    }
    pub(super) fn variables(&self) -> &[Option<VariableColumn>] {
        self.variables
            .as_ref()
            .map_or(&[], |values| values.columns.as_slice())
    }
    pub(super) fn variables_mut(&mut self) -> &mut [Option<VariableColumn>] {
        self.variables
            .as_mut()
            .map_or(&mut [], |values| values.columns.as_mut_slice())
    }
    fn grow_rows(&mut self, schema: &Schema, node: usize, rows: usize) -> Result<(), Error> {
        if rows <= self.capacity {
            self.rows = rows;
            return Ok(());
        }
        if self.variables().iter().any(Option::is_some) {
            return Err(Error::codec(
                ErrorKind::Unsupported,
                "growing variable element records is not qualified",
            ));
        }
        // Geometric growth keeps the cost of copying previous events linear
        // in the batch size. Retry the exact extent under memory pressure.
        let capacity = rows.max(self.capacity.saturating_mul(2));
        let allocate = |n| Self::new_node(self.columns.budget(), schema, node, n);
        let mut replacement = match allocate(capacity) {
            Err(e) if e.kind == ErrorKind::ResourceLimit && capacity > rows => allocate(rows)?,
            result => result?,
        };
        replacement.rows = rows;
        if let (Some(old), Some(new)) = (self.validity(), replacement.validity_mut()) {
            new[..self.rows].copy_from_slice(old);
        }
        for index in 0..self.columns.as_slice().len() {
            let target = replacement.columns.as_slice()[index];
            if let Some(slot) = target.slot {
                replacement.values.as_mut_slice()[slot]
                    .as_mut()
                    .expect("primitive storage")
                    .copy_at(target.offset, self.primitive_column(index));
            }
            let start = index * replacement.capacity;
            let old = index * self.capacity;
            replacement.assigned.as_mut().unwrap().as_mut_slice()[start..start + self.rows]
                .copy_from_slice(
                    &self
                        .assigned
                        .as_ref()
                        .expect("unpublished element storage")
                        .as_slice()[old..old + self.rows],
                );
        }
        *self = replacement;
        Ok(())
    }
    fn variable(&self, index: usize) -> Result<&VariableColumn, Error> {
        self.variables()
            .get(index)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("field is not variable storage"))
    }
    fn variable_assignment(
        &mut self,
        field: usize,
        row: usize,
    ) -> Result<(&mut u8, &mut VariableColumn), Error> {
        let assigned = &mut self
            .assigned
            .as_mut()
            .expect("unpublished builder storage")
            .as_mut_slice()[field * self.capacity + row];
        if *assigned != 0 {
            return Err(invalid("duplicate record field assignment"));
        }
        let column = self
            .variables
            .as_mut()
            .and_then(|values| {
                values
                    .columns
                    .as_mut_slice()
                    .get_mut(field)
                    .and_then(Option::as_mut)
            })
            .ok_or_else(|| invalid("field is not variable storage"))?;
        Ok((assigned, column))
    }
}
pub(crate) fn primitive_sequence_at<'a>(
    storage: &'a RecordStorage,
    field: usize,
    dimensions: &'a [usize],
) -> Result<crate::PrimitiveSequenceColumns<'a>, Error> {
    match storage.variable(field)? {
        VariableColumn::PrimitiveSequence(values) => Ok(values.view(dimensions)),
        _ => Err(invalid("primitive sequence field required")),
    }
}

impl RecordBuilder<'_> {
    /// Assign one row of a primitive sequence in row-major order.
    pub fn set_primitive_sequence(
        &mut self,
        name: &[u8],
        value: PrimitiveSlice<'_>,
    ) -> Result<(), Error> {
        self.set_primitive_sequence_using(name, |values, row| values.append_native(row, value))
    }

    pub(crate) fn set_primitive_sequence_wire(
        &mut self,
        name: &[u8],
        bytes: &[u8],
    ) -> Result<(), Error> {
        self.set_primitive_sequence_using(name, |values, row| values.append_wire(row, bytes))
    }

    fn set_primitive_sequence_using(
        &mut self,
        name: &[u8],
        assign: impl FnOnce(&mut PrimitiveSequenceStorage, usize) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let field = self.field_named(name)?;
        let (assigned, column) = self.storage.variable_assignment(field.index, self.row)?;
        let VariableColumn::PrimitiveSequence(values) = column else {
            return Err(invalid("primitive sequence field required"));
        };
        assign(values, self.row)?;
        *assigned = 1;
        Ok(())
    }

    pub fn set_bytes(&mut self, name: &[u8], value: &[u8]) -> Result<(), Error> {
        let field = self.field_named(name)?;
        if field.shape() != Some(Shape::Bytes) {
            return Err(invalid("byte field required"));
        }
        let (assigned, column) = self.storage.variable_assignment(field.index, self.row)?;
        let VariableColumn::Bytes {
            offsets,
            bytes,
            used,
        } = column
        else {
            unreachable!("validated byte storage")
        };
        let start = offsets.as_slice()[self.row];
        if start != *used {
            return Err(invalid("byte rows must be built in order"));
        }
        let end = start
            .checked_add(value.len())
            .ok_or_else(|| invalid("byte length overflow"))?;
        if end > bytes.len() {
            let capacity = end.max(bytes.len().saturating_mul(2));
            bytes.resize(capacity).or_else(|error| {
                if error.kind == ErrorKind::ResourceLimit && capacity > end {
                    bytes.resize(end)
                } else {
                    Err(error)
                }
            })?;
        }
        bytes.as_mut_slice()[start..end].copy_from_slice(value);
        *used = end;
        offsets.as_mut_slice()[self.row + 1] = end;
        *assigned = 1;
        Ok(())
    }
    pub fn sequence(&mut self, name: &[u8], len: usize) -> Result<SequenceBuilder<'_>, Error> {
        let field = self.field_named(name)?;
        if field.shape() != Some(Shape::Sequence) {
            return Err(invalid("sequence field required"));
        }
        let (assigned, column) = self.storage.variable_assignment(field.index, self.row)?;
        let VariableColumn::Sequence {
            offsets,
            elements,
            node,
            source,
            ..
        } = column
        else {
            unreachable!("validated sequence storage")
        };
        let start = offsets.as_slice()[self.row];
        if start != elements.rows {
            return Err(invalid("sequence rows must be built in order"));
        }
        let end = start
            .checked_add(len)
            .ok_or_else(|| invalid("sequence length overflow"))?;
        elements.grow_rows(self.schema, *node, end)?;
        offsets.as_mut_slice()[self.row + 1] = end;
        *assigned = 1;
        Ok(SequenceBuilder {
            schema: self.schema,
            storage: elements,
            node: *node,
            start,
            len,
            source,
        })
    }
}
/// Checked construction of general sequences whose elements are records.
/// Element storage is contiguous native columns; it is not one box per element.
pub struct SequenceBuilder<'a> {
    schema: &'a Schema,
    storage: &'a mut RecordStorage,
    node: usize,
    start: usize,
    len: usize,
    source: &'a mut Option<SourceClass>,
}
impl SequenceBuilder<'_> {
    pub(crate) fn compatible(&self, schema: &Schema) -> bool {
        super::compatible(self.schema.fields_for(self.node), schema.fields(), 0)
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn element(&mut self, index: usize) -> Result<RecordBuilder<'_>, Error> {
        if index >= self.len {
            return Err(invalid("sequence element out of bounds"));
        }
        if let Some(validity) = self.storage.validity_mut() {
            let slot = &mut validity[self.start + index];
            if *slot != 0 {
                return Err(invalid("duplicate optional slot disposition"));
            }
            *slot = 2;
        }
        Ok(RecordBuilder {
            schema: self.schema,
            storage: self.storage,
            node: self.node,
            row: self.start + index,
        })
    }
    pub(crate) fn source(&mut self, source: &SourceClass) -> Result<(), Error> {
        if self.source.as_ref().is_some_and(|old| {
            old.name() != source.name()
                || old.version() != source.version()
                || old.checksum() != source.checksum()
        }) {
            return Err(invalid("sequence source class changed"));
        }
        *self.source = Some(source.clone());
        Ok(())
    }
    /// Mark an Optional slot absent, consuming no element payload or reference.
    pub fn absent(&mut self, index: usize) -> Result<(), Error> {
        if index >= self.len {
            return Err(invalid("sequence element out of bounds"));
        }
        let validity = self
            .storage
            .validity_mut()
            .ok_or_else(|| invalid("sequence elements are not optional"))?;
        let slot = &mut validity[self.start + index];
        if *slot != 0 {
            return Err(invalid("duplicate optional slot disposition"));
        }
        *slot = 1;
        Ok(())
    }
    pub(crate) fn validate_element(&self, index: usize) -> Result<(), Error> {
        self.storage.validate_row(self.start + index)
    }
    pub(crate) fn validate_present_element(&self, index: usize) -> Result<(), Error> {
        if self
            .storage
            .validity()
            .is_some_and(|validity| validity[self.start + index] == 1)
        {
            return Err(invalid("dense sequence slot is marked absent"));
        }
        self.validate_element(index)
    }
}

/// Byte-preserving bulk offsets and data; text validation remains explicit.
#[derive(Clone, Copy)]
pub struct BytesColumns<'a> {
    offsets: &'a [usize],
    bytes: &'a [u8],
}
impl<'a> BytesColumns<'a> {
    pub(crate) fn from_parts(offsets: &'a [usize], bytes: &'a [u8]) -> Self {
        Self { offsets, bytes }
    }
    pub fn offsets(&self) -> &'a [usize] {
        self.offsets
    }
    pub fn data(&self) -> &'a [u8] {
        self.bytes
    }
    pub fn len(&self) -> usize {
        self.offsets.len() - 1
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn utf8(&self, row: usize) -> Result<&'a str, Error> {
        crate::strings::utf8(self.row(row)?)
    }

    pub fn row(&self, row: usize) -> Result<&'a [u8], Error> {
        if row >= self.len() {
            return Err(invalid("byte row out of bounds"));
        }
        Ok(&self.bytes[self.offsets[row]..self.offsets[row + 1]])
    }
}
/// Variable-length record sequences across the rows of a batch.
#[derive(Clone, Copy)]
pub struct SequenceColumns<'a> {
    offsets: &'a [usize],
    elements: RecordColumns<'a>,
    source: Option<&'a SourceClass>,
}
impl<'a> SequenceColumns<'a> {
    pub fn offsets(&self) -> &'a [usize] {
        self.offsets
    }
    pub fn elements(&self) -> RecordColumns<'a> {
        self.elements
    }
    /// Validity and masked native child values for Optional(Record) elements.
    pub fn optional_elements(&self) -> Result<OptionalColumns<'a>, Error> {
        let validity = self
            .elements
            .storage
            .validity()
            .ok_or_else(|| invalid("sequence elements are not optional"))?;
        Ok(OptionalColumns {
            values: self.elements,
            validity,
        })
    }
    pub fn len(&self) -> usize {
        self.offsets.len() - 1
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn source_class(&self) -> Option<&'a SourceClass> {
        self.source
    }
    pub fn row(&self, row: usize) -> Result<SequenceView<'a>, Error> {
        if row >= self.len() {
            return Err(invalid("sequence row out of bounds"));
        }
        Ok(SequenceView {
            elements: self.elements,
            range: self.offsets[row]..self.offsets[row + 1],
            source: self.source,
        })
    }
}
/// One row’s sequence, including any empty slots in a sparse collection.
#[derive(Clone)]
pub struct SequenceView<'a> {
    elements: RecordColumns<'a>,
    range: Range<usize>,
    source: Option<&'a SourceClass>,
}
impl<'a> SequenceView<'a> {
    pub fn len(&self) -> usize {
        self.range.len()
    }
    pub fn is_empty(&self) -> bool {
        self.range.is_empty()
    }
    pub fn source_class(&self) -> Option<&'a SourceClass> {
        self.source
    }
    pub fn row(&self, index: usize) -> Result<RecordView<'a>, Error> {
        if index >= self.len() {
            return Err(invalid("sequence element out of bounds"));
        }
        self.elements.row(self.range.start + index)
    }
    pub fn optional_row(&self, index: usize) -> Result<Option<RecordView<'a>>, Error> {
        if index >= self.len() {
            return Err(invalid("sequence element out of bounds"));
        }
        let validity = self
            .elements
            .storage
            .validity()
            .ok_or_else(|| invalid("sequence elements are not optional"))?;
        let row = self.range.start + index;
        if validity[row] == 0 {
            Ok(None)
        } else {
            self.elements.row(row).map(Some)
        }
    }
}

/// Optional record values and one 0/1 validity byte per serialized slot.
/// Native child columns include masked slots; values there are unspecified.
#[derive(Clone, Copy)]
pub struct OptionalColumns<'a> {
    values: RecordColumns<'a>,
    validity: &'a [u8],
}
impl<'a> OptionalColumns<'a> {
    pub fn validity(&self) -> &'a [u8] {
        self.validity
    }
    /// Bulk child storage; pair it with validity. Row access rejects absent values.
    pub fn values(&self) -> RecordColumns<'a> {
        self.values
    }
    pub fn len(&self) -> usize {
        self.validity.len()
    }
    pub fn is_empty(&self) -> bool {
        self.validity.is_empty()
    }
    pub fn row(&self, index: usize) -> Result<Option<RecordView<'a>>, Error> {
        if index >= self.len() {
            return Err(invalid("optional row out of bounds"));
        }
        if self.validity[index] == 0 {
            Ok(None)
        } else {
            self.values.row(index).map(Some)
        }
    }
}
pub(crate) fn bytes(storage: &RecordStorage, index: usize) -> Result<BytesColumns<'_>, Error> {
    let VariableColumn::Bytes {
        offsets,
        bytes,
        used,
    } = storage.variable(index)?
    else {
        return Err(invalid("byte field required"));
    };
    Ok(BytesColumns {
        offsets: offsets.as_slice(),
        bytes: &bytes.as_slice()[..*used],
    })
}

pub(crate) fn choice<'a>(
    schema: &'a Schema,
    storage: &'a RecordStorage,
    field: &FieldHandle,
    backing_field: usize,
    offset: isize,
) -> Result<ChoiceColumns<'a>, Error> {
    let VariableColumn::Choice(values) = storage.variable(backing_field)? else {
        return Err(invalid("choice field required"));
    };
    Ok(ChoiceColumns {
        schema,
        values,
        offset,
        node: schema.child(field.index).expect("choice child node"),
        shape: field.shape().expect("choice shape"),
    })
}
pub(crate) fn sequence<'a>(
    schema: &'a Schema,
    storage: &'a RecordStorage,
    field: &FieldHandle,
    offset: isize,
) -> Result<SequenceColumns<'a>, Error> {
    sequence_at(
        schema,
        storage,
        field,
        backing_index(field.index, offset),
        offset,
    )
}
pub(crate) fn sequence_at<'a>(
    schema: &'a Schema,
    storage: &'a RecordStorage,
    field: &FieldHandle,
    backing_field: usize,
    offset: isize,
) -> Result<SequenceColumns<'a>, Error> {
    let VariableColumn::Sequence {
        offsets,
        elements,
        source,
        ..
    } = storage.variable(backing_field)?
    else {
        return Err(invalid("sequence field required"));
    };
    Ok(SequenceColumns {
        offsets: offsets.as_slice(),
        elements: RecordColumns::new_at(
            schema,
            elements,
            schema.child(field.index).expect("sequence element node"),
            offset,
        ),
        source: source.as_ref(),
    })
}
impl<'a> RecordView<'a> {
    pub fn utf8(&self, field: &FieldHandle) -> Result<&'a str, Error> {
        crate::strings::utf8(self.bytes(field)?)
    }

    pub fn bytes(&self, field: &FieldHandle) -> Result<&'a [u8], Error> {
        self.check(field)?;
        bytes(self.storage, backing_index(field.index, self.field_offset))?.row(self.row)
    }
    pub fn sequence(&self, field: &FieldHandle) -> Result<SequenceView<'a>, Error> {
        self.check(field)?;
        sequence(self.schema, self.storage, field, self.field_offset)?.row(self.row)
    }
    pub fn i32(&self, field: &FieldHandle) -> Result<i32, Error> {
        match self.scalar(field)? {
            ScalarValue::I32(value) => Ok(value),
            _ => Err(invalid("value is not i32")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FieldType, RecordField};

    #[test]
    fn sequence_growth_retries_exact_capacity_under_pressure() -> Result<(), Error> {
        let budget = MemoryBudget::new(128 * 1024)?;
        let schema = Schema::record(
            &budget,
            b"slot",
            &[RecordField {
                name: b"n",
                value: FieldType::Primitive(PrimitiveType::I32),
            }],
        )?;
        let mut slots = RecordStorage::new(&budget, &schema, 8)?;
        for i in 0..8 {
            slots.set(0, i, ScalarValue::I32(i as i32))?;
        }
        // Permit the old and new allocations to coexist for exactly nine
        // slots. A speculative allocation of sixteen must be released.
        let exact = RecordStorage::new(&budget, &schema, 9)?;
        let limit = budget.snapshot().retained_bytes;
        drop(exact);
        budget.set_limit(limit)?;
        slots.grow_rows(&schema, 0, 9)?;
        assert_eq!(slots.capacity, 9);
        slots.set(0, 8, ScalarValue::I32(8))?;
        super::super::validate(&mut slots)?;
        assert_eq!(
            slots.primitive_column(0),
            PrimitiveSlice::I32(&[0, 1, 2, 3, 4, 5, 6, 7, 8])
        );
        Ok(())
    }
}
