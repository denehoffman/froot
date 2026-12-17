use crate::primitive::PrimitiveColumn;
use crate::resources::BudgetArray;
use crate::{
    Error, ErrorKind, FieldHandle, MemoryBudget, PrimitiveSlice, PrimitiveType, Reservation,
    ScalarValue, Schema, SourceClass,
};
use std::rc::Rc;
pub(crate) mod choice;
mod concatenate;
mod path;
pub use path::MemberPath;
pub(crate) mod variable;
pub use choice::{ChoiceColumns, ChoiceValue};
use variable::VariableColumns;
pub use variable::{BytesColumns, OptionalColumns, SequenceBuilder, SequenceColumns, SequenceView};

#[derive(Clone, Copy, Default)]
struct ColumnOffset {
    slot: Option<usize>,
    offset: usize,
    per_row: usize,
    active: bool,
}
/// Shared native structural columns, used for standalone records and event rows.
pub(crate) struct RecordStorage {
    rows: usize,
    // Column stride while building a variable-length sequence. Only the
    // first `rows` values of each column are visible to the caller.
    capacity: usize,
    columns: BudgetArray<ColumnOffset>,
    values: BudgetArray<Option<PrimitiveColumn>>,
    assigned: Option<crate::BudgetBuffer>,
    variables: Option<Box<VariableColumns>>,
}
impl RecordStorage {
    pub(crate) fn retain_members(
        &mut self,
        schema: &Schema,
        sources: &[usize],
    ) -> Result<(), Error> {
        debug_assert!(self.assigned.is_none());
        let budget = self.columns.budget().clone();
        let mut columns = BudgetArray::filled(&budget, sources.len(), ColumnOffset::default(), 0)?;
        let mut sizes = [None::<usize>; PrimitiveType::ALL.len()];
        for (target, &source) in columns.as_mut_slice().iter_mut().zip(sources) {
            *target = self.columns.as_slice()[source];
            if let Some(slot) = target.slot {
                let size = sizes[slot].get_or_insert(0);
                target.offset = *size;
                *size += target.per_row * self.rows;
            }
        }
        for (slot, values) in self.values.as_mut_slice().iter_mut().enumerate() {
            let Some(size) = sizes[slot] else {
                *values = None;
                continue;
            };
            let old = values.as_ref().expect("assigned primitive slot").view();
            if size != old.len() {
                let mut retained = PrimitiveColumn::new(&budget, old.kind(), size)?;
                for (target, &source) in columns.as_slice().iter().zip(sources) {
                    if target.slot == Some(slot) {
                        let start = self.columns.as_slice()[source].offset;
                        let count = target.per_row * self.rows;
                        retained.copy_at(target.offset, old.range(start..start + count));
                    }
                }
                *values = Some(retained);
            }
        }
        self.columns = columns;
        self.retain_variable_members(&budget, schema, sources)
    }

    pub(crate) fn validate_row(&self, row: usize) -> Result<(), Error> {
        if let Some(validity) = self.validity() {
            match validity[row] {
                1 => return Ok(()),
                2 => (),
                _ => return Err(invalid("missing optional slot disposition")),
            }
        }
        let flags = self
            .assigned
            .as_ref()
            .expect("unpublished output")
            .as_slice();
        if (0..self.columns.as_slice().len()).any(|field| flags[field * self.capacity + row] == 0) {
            return Err(invalid("missing required record value"));
        }
        for variable in self.variables().iter().flatten() {
            variable.validate_row(row)?;
        }
        Ok(())
    }
    pub(crate) fn new(budget: &MemoryBudget, schema: &Schema, rows: usize) -> Result<Self, Error> {
        Self::new_node(budget, schema, 0, rows)
    }
    pub(crate) fn new_node(
        budget: &MemoryBudget,
        schema: &Schema,
        node: usize,
        rows: usize,
    ) -> Result<Self, Error> {
        Self::new_active(budget, schema, node, rows, |index| {
            schema.active_in(node, index)
        })
    }
    pub(crate) fn new_field(
        budget: &MemoryBudget,
        schema: &Schema,
        field: usize,
        rows: usize,
    ) -> Result<Self, Error> {
        let record = (schema.shape_at(field) == Some(crate::Shape::Record))
            .then(|| schema.child(field).expect("record child"));
        Self::new_active(budget, schema, 0, rows, |index| {
            index == field || record.is_some_and(|node| schema.active_in(node, index))
        })
    }
    pub(crate) fn new_columns(
        budget: &MemoryBudget,
        schema: &Schema,
        fields: &[usize],
        rows: usize,
    ) -> Result<Self, Error> {
        Self::new_active(budget, schema, 0, rows, |index| fields.contains(&index))
    }
    fn new_active(
        budget: &MemoryBudget,
        schema: &Schema,
        node: usize,
        rows: usize,
        active: impl Fn(usize) -> bool,
    ) -> Result<Self, Error> {
        let overflow = || {
            Error::new(
                ErrorKind::ResourceLimit,
                "record column capacity",
                0,
                rows as u64,
            )
        };
        let mut columns =
            BudgetArray::filled(budget, schema.field_count(), ColumnOffset::default(), 0)?;
        let mut sizes = [None::<usize>; PrimitiveType::ALL.len()];
        for (index, column) in columns.as_mut_slice().iter_mut().enumerate() {
            column.active = active(index);
            if column.active
                && let Some((kind, per_row)) = schema.primitive_extent(index)
            {
                let at = sizes[kind as usize].get_or_insert(0);
                *column = ColumnOffset {
                    slot: Some(kind as usize),
                    offset: *at,
                    per_row,
                    active: true,
                };
                *at = at
                    .checked_add(rows.checked_mul(per_row).ok_or_else(overflow)?)
                    .ok_or_else(overflow)?;
            }
        }
        let mut values = BudgetArray::empty_slots(budget, sizes.iter().flatten().count())?;
        let mut slots = [0; PrimitiveType::ALL.len()];
        let mut next = 0;
        for kind in PrimitiveType::ALL {
            if let Some(len) = sizes[kind as usize] {
                slots[kind as usize] = next;
                values.as_mut_slice()[next] = Some(PrimitiveColumn::new(budget, kind, len)?);
                next += 1;
            }
        }
        for column in columns.as_mut_slice() {
            column.slot = column.slot.map(|kind| slots[kind]);
        }
        let mut assigned = budget.allocate_buffer(
            schema
                .field_count()
                .checked_mul(rows)
                .ok_or_else(overflow)?,
        )?;
        for index in 0..schema.field_count() {
            if !active(index) {
                assigned.as_mut_slice()[index * rows..(index + 1) * rows].fill(1);
            }
        }
        let variables = variable::columns(budget, schema, node, rows, active)?;
        Ok(Self {
            rows,
            capacity: rows,
            columns,
            values,
            assigned: Some(assigned),
            variables,
        })
    }
    fn mark(&mut self, field: usize, row: usize) -> Result<(), Error> {
        let slot = &mut self
            .assigned
            .as_mut()
            .expect("unpublished builder storage")
            .as_mut_slice()[field * self.capacity + row];
        if *slot != 0 {
            return Err(invalid("duplicate record field assignment"));
        }
        *slot = 1;
        Ok(())
    }
    fn set(&mut self, field: usize, row: usize, value: ScalarValue) -> Result<(), Error> {
        self.mark(field, row)?;
        let column = self.columns.as_slice()[field];
        self.values.as_mut_slice()[column.slot.expect("primitive column")]
            .as_mut()
            .expect("primitive storage")
            .set(column.offset + row, value);
        Ok(())
    }
    pub(crate) fn set_encoded(
        &mut self,
        field: usize,
        row: usize,
        kind: PrimitiveType,
        bytes: &[u8],
        encoding: crate::leaf::Encoding,
    ) -> Result<(), Error> {
        let column = self.columns.as_slice()[field];
        let width = encoding.width(kind.width());
        if bytes.len() != column.per_row * width {
            return Err(Error::codec(ErrorKind::Malformed, "fixed leaf byte width"));
        }
        self.mark(field, row)?;
        let values = self.values.as_mut_slice()[column.slot.expect("fixed primitive column")]
            .as_mut()
            .expect("primitive storage");
        let start = column.offset + row * column.per_row;
        if column.per_row == 1 {
            values.set(start, encoding.decode(kind, bytes)?);
            return Ok(());
        }
        for (index, bytes) in bytes.chunks_exact(width).enumerate() {
            values.set(start + index, encoding.decode(kind, bytes)?);
        }
        Ok(())
    }

    fn set_array(
        &mut self,
        field: usize,
        row: usize,
        input: PrimitiveSlice<'_>,
    ) -> Result<(), Error> {
        self.mark(field, row)?;
        let column = self.columns.as_slice()[field];
        self.values.as_mut_slice()[column.slot.expect("fixed primitive column")]
            .as_mut()
            .expect("primitive storage")
            .copy_at(column.offset + row * column.per_row, input);
        Ok(())
    }

    pub(crate) fn mark_record(&mut self, field: usize, row: usize) -> Result<(), Error> {
        self.mark(field, row)
    }
    pub(crate) fn mark_column(&mut self, field: usize) {
        self.assigned
            .as_mut()
            .expect("unpublished output")
            .as_mut_slice()[field * self.capacity..field * self.capacity + self.rows]
            .fill(1);
    }
    pub(crate) fn primitive_output(&mut self, field: usize) -> (usize, &mut PrimitiveColumn) {
        self.mark_column(field);
        let column = self.columns.as_slice()[field];
        let values = self.values.as_mut_slice()[column.slot.expect("primitive column")]
            .as_mut()
            .expect("primitive storage");
        (column.offset, values)
    }
    fn scalar(&self, field: usize, row: usize) -> ScalarValue {
        self.primitive_column(field)
            .get(row)
            .expect("validated primitive row")
    }
    pub(crate) fn primitive_column(&self, field: usize) -> PrimitiveSlice<'_> {
        let column = self.columns.as_slice()[field];
        self.values.as_slice()[column.slot.expect("primitive column")]
            .as_ref()
            .expect("primitive storage")
            .range(column.offset..column.offset + self.rows * column.per_row)
    }
    fn has_field(&self, index: usize) -> bool {
        self.columns
            .as_slice()
            .get(index)
            .is_some_and(|field| field.active)
    }
}
/// Checked working storage. Partial codec output is never a loaded value.
pub struct RecordBuilder<'a> {
    schema: &'a Schema,
    node: usize,
    storage: &'a mut RecordStorage,
    row: usize,
}
impl<'a> RecordBuilder<'a> {
    pub(crate) fn new(schema: &'a Schema, storage: &'a mut RecordStorage) -> Self {
        Self::for_row(schema, storage, 0)
    }
    pub(crate) fn for_row(schema: &'a Schema, storage: &'a mut RecordStorage, row: usize) -> Self {
        Self {
            schema,
            storage,
            row,
            node: 0,
        }
    }
    pub fn field_named(&self, name: &[u8]) -> Result<FieldHandle, Error> {
        self.schema
            .member_named(self.node, name)
            .ok_or_else(|| invalid("missing record builder field"))
    }
    pub(crate) fn compatible(&self, schema: &Schema) -> bool {
        compatible(self.schema.fields_for(self.node), schema.fields(), 0)
    }
    pub fn set(&mut self, name: &[u8], value: ScalarValue) -> Result<(), Error> {
        self.set_field(self.field_named(name)?.index, value)
    }
    pub(crate) fn set_at(&mut self, position: usize, value: ScalarValue) -> Result<(), Error> {
        let field = self
            .schema
            .member_index(self.node, position)
            .ok_or_else(|| invalid("missing record member"))?;
        self.set_field(field, value)
    }
    fn set_field(&mut self, field: usize, value: ScalarValue) -> Result<(), Error> {
        if self.schema.primitive_at(field) != Some(value.kind()) {
            return Err(invalid("record primitive type mismatch"));
        }
        self.storage.set(field, self.row, value)
    }
    /// The prepared layout uses local field indices. Translate into the enclosing
    /// record's storage after the caller has checked schema compatibility.
    pub(crate) fn set_wire_at(&mut self, position: usize, bytes: &[u8]) -> Result<(), Error> {
        let field = self
            .schema
            .member_index(self.node, position)
            .ok_or_else(|| invalid("missing record member"))?;
        let (kind, _) = self
            .schema
            .primitive_extent(field)
            .ok_or_else(|| invalid("expected a primitive or fixed array"))?;
        self.storage
            .set_encoded(field, self.row, kind, bytes, crate::leaf::Encoding::Native)
    }

    /// Assign one fixed array in row-major order.
    pub fn set_fixed_array(&mut self, name: &[u8], input: PrimitiveSlice<'_>) -> Result<(), Error> {
        let field = self.field_named(name)?;
        if field.shape() != Some(crate::Shape::FixedArray(input.kind()))
            || self.schema.primitive_extent(field.index) != Some((input.kind(), input.len()))
        {
            return Err(invalid("fixed array element type or extent mismatch"));
        }
        self.storage.set_array(field.index, self.row, input)
    }

    pub fn record(&mut self, name: &[u8]) -> Result<RecordBuilder<'_>, Error> {
        let field = self.field_named(name)?;
        self.child_builder(field.index)
    }

    pub(crate) fn record_at(&mut self, position: usize) -> Result<RecordBuilder<'_>, Error> {
        let index = self
            .schema
            .member_index(self.node, position)
            .ok_or_else(|| invalid("missing record member"))?;
        self.child_builder(index)
    }

    fn child_builder(&mut self, index: usize) -> Result<RecordBuilder<'_>, Error> {
        if self.schema.shape_at(index) != Some(crate::Shape::Record) {
            return Err(invalid("record builder requires a record field"));
        }
        let node = self
            .schema
            .child(index)
            .ok_or_else(|| invalid("record builder requires a record field"))?;
        self.storage.mark(index, self.row)?;
        Ok(RecordBuilder {
            schema: self.schema,
            node,
            storage: self.storage,
            row: self.row,
        })
    }
}
pub(crate) fn slots(budget: &MemoryBudget, schema: &Schema) -> Result<RecordStorage, Error> {
    RecordStorage::new(budget, schema, 1)
}
pub(crate) fn validate(storage: &mut RecordStorage) -> Result<(), Error> {
    for row in 0..storage.rows {
        storage.validate_row(row)?;
    }
    finish_validated_rows(storage)
}

/// Finish an unpublished record after the decoder has checked every row
/// with `validate_row` at its original input position.
pub(crate) fn finish_validated_rows(storage: &mut RecordStorage) -> Result<(), Error> {
    debug_assert!((0..storage.rows).all(|row| storage.validate_row(row).is_ok()));
    for variable in storage.variables_mut().iter_mut().flatten() {
        variable.finish()?;
    }
    storage.assigned = None;
    if let Some(validity) = storage.validity_mut() {
        for value in validity {
            *value -= 1;
        }
    }
    Ok(())
}

struct ObjectData {
    schema: Schema,
    source: SourceClass,
    slots: RecordStorage,
    standalone_key: Option<u64>,
    _charge: Reservation,
}
/// An immutable standalone value. It retains its schema, source evidence and
/// charged storage, without retaining a source or inventing event coordinates.
#[derive(Clone)]
pub struct LoadedObject {
    data: Rc<ObjectData>,
}
impl LoadedObject {
    pub(crate) fn new(
        schema: Schema,
        source: SourceClass,
        slots: RecordStorage,
        charge: Reservation,
    ) -> Self {
        Self {
            data: Rc::new(ObjectData {
                schema,
                source,
                slots,
                standalone_key: None,
                _charge: charge,
            }),
        }
    }
    pub(crate) fn control_bytes() -> u64 {
        (std::mem::size_of::<ObjectData>() + 2 * std::mem::size_of::<usize>()) as u64
    }

    /// A lazy collection reader can recycle a fixed record after its last
    /// borrower releases it. Keep the assignment flags for the next decode.
    /// Only return the object after the new row has passed validation.
    pub(crate) fn decode_slot(
        previous: Option<Self>,
        schema: &Schema,
        source: &SourceClass,
        budget: &MemoryBudget,
        decode: impl FnOnce(&mut RecordBuilder<'_>) -> Result<(), Error>,
    ) -> Result<Self, Error> {
        let reusable = previous.filter(|object| {
            object.schema().same_dataset(schema)
                && object.data.slots.assigned.is_some()
                && Rc::strong_count(&object.data) == 1
        });
        let mut object = match reusable {
            Some(object) => object,
            None => Self::new(
                schema.clone(),
                source.clone(),
                slots(budget, schema)?,
                budget.reserve(Self::control_bytes())?,
            ),
        };
        let storage = &mut Rc::get_mut(&mut object.data).expect("unique slot").slots;
        if storage.variables.is_none() {
            debug_assert!(storage.columns.as_slice().iter().all(|c| c.active));
            storage
                .assigned
                .as_mut()
                .expect("slot flags")
                .as_mut_slice()
                .fill(0);
        }
        decode(&mut RecordBuilder::new(schema, storage))?;
        if storage.variables.is_some() {
            validate(storage)?;
        } else {
            storage.validate_row(0)?;
        }
        Ok(object)
    }

    pub(crate) fn set_standalone_key(&mut self, offset: u64) {
        Rc::get_mut(&mut self.data)
            .expect("newly decoded object")
            .standalone_key = Some(offset);
    }

    pub(crate) fn matches_key(&self, key: &crate::KeyDescriptor<'_>) -> bool {
        self.data.standalone_key == Some(key.offset()) && key.belongs_to(self.data._charge.owner())
    }
    pub fn schema(&self) -> &Schema {
        &self.data.schema
    }
    /// Whether these handles retain the same object in one loaded context.
    pub fn same_instance(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.data, &other.data)
    }

    pub fn source_class(&self) -> &SourceClass {
        &self.data.source
    }
    pub fn record(&self) -> RecordView<'_> {
        RecordView {
            schema: &self.data.schema,
            storage: &self.data.slots,
            row: 0,
            node: 0,
            field_offset: 0,
        }
    }
}
/// Borrowed access over loaded storage. All fallible I/O precedes publication.
#[derive(Clone, Copy)]
pub struct RecordView<'a> {
    schema: &'a Schema,
    storage: &'a RecordStorage,
    row: usize,
    node: usize,
    field_offset: isize,
}
impl<'a> RecordView<'a> {
    // Schema::record copies record descriptors contiguously. Binding checks
    // logical compatibility and this uniform index translation once, allowing
    // prepared handles to address existing storage without per-row lookup.
    pub(crate) fn rebind<'b>(self, schema: &'b Schema) -> RecordView<'b>
    where
        'a: 'b,
    {
        RecordView {
            schema,
            storage: self.storage,
            row: self.row,
            node: 0,
            field_offset: backing_index(self.schema.record_start(self.node), self.field_offset)
                as isize,
        }
    }
    pub(crate) fn compatible(&self, schema: &Schema) -> bool {
        compatible(self.fields(), schema.fields(), 0)
    }
    pub fn fields(&self) -> crate::Fields {
        self.schema.fields_for(self.node)
    }
    #[inline]
    pub fn field_named(&self, name: &[u8]) -> Result<Option<FieldHandle>, Error> {
        Ok(self.schema.member_named(self.node, name))
    }
    fn check(&self, field: &FieldHandle) -> Result<(), Error> {
        if !self.schema.contains(self.node, field)
            || !self
                .storage
                .has_field(backing_index(field.index, self.field_offset))
        {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "foreign field or wrong record scope",
                0,
                0,
            ));
        }
        Ok(())
    }
    pub fn record(&self, field: &FieldHandle) -> Result<Self, Error> {
        self.check(field)?;
        if field.shape() != Some(crate::Shape::Record) {
            return Err(invalid("value is not a record"));
        }
        let node = self
            .schema
            .child(field.index)
            .ok_or_else(|| invalid("value is not a record"))?;
        Ok(Self {
            schema: self.schema,
            storage: self.storage,
            row: self.row,
            node,
            field_offset: self.field_offset,
        })
    }
    /// Emit a prepared numeric member from one row of its backing column.
    /// The column already records the extent, including singleton arrays.
    pub(crate) fn write_wire(&self, field: &FieldHandle, dest: &mut [u8]) -> Result<(), Error> {
        self.check(field)?;
        let index = backing_index(field.index, self.field_offset);
        let width = self.storage.columns.as_slice()[index].per_row;
        let values = self.storage.primitive_column(index);
        if width == 1 {
            values
                .get(self.row)
                .expect("validated primitive row")
                .write_wire(dest);
        } else {
            let start = self.row * width;
            values.range(start..start + width).write_be(dest);
        }
        Ok(())
    }

    #[inline]
    pub fn scalar(&self, field: &FieldHandle) -> Result<ScalarValue, Error> {
        self.check(field)?;
        if self.schema.primitive_at(field.index).is_none() {
            return Err(invalid("value is not a primitive"));
        }
        Ok(self
            .storage
            .scalar(backing_index(field.index, self.field_offset), self.row))
    }
    pub fn primitive_sequence(
        &self,
        field: &FieldHandle,
    ) -> Result<crate::PrimitiveSequenceView<'a>, Error> {
        self.check(field)?;
        crate::Column::from_record(self.schema, self.storage, field, self.field_offset)?
            .as_primitive_sequence()?
            .row(self.row)
    }

    pub fn fixed_array(&self, field: &FieldHandle) -> Result<crate::FixedArrayView<'a>, Error> {
        self.check(field)?;
        crate::Column::from_record(self.schema, self.storage, field, self.field_offset)?
            .as_fixed_array()?
            .row(self.row)
    }
    pub fn f64(&self, field: &FieldHandle) -> Result<f64, Error> {
        match self.scalar(field)? {
            ScalarValue::F64(v) => Ok(v),
            _ => Err(invalid("value is not f64")),
        }
    }
    pub fn u32(&self, field: &FieldHandle) -> Result<u32, Error> {
        match self.scalar(field)? {
            ScalarValue::U32(v) => Ok(v),
            _ => Err(invalid("value is not u32")),
        }
    }
}
/// Borrowed native columns for one structural record node.
#[derive(Clone, Copy)]
pub struct RecordColumns<'a> {
    schema: &'a Schema,
    storage: &'a RecordStorage,
    node: usize,
    field_offset: isize,
}
impl std::fmt::Debug for RecordColumns<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordColumns")
            .field("rows", &self.len())
            .finish_non_exhaustive()
    }
}
impl<'a> RecordColumns<'a> {
    pub fn len(&self) -> usize {
        self.storage.rows
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub(crate) fn compatible(&self, schema: &Schema) -> bool {
        self.storage.validity().is_none() && compatible(self.fields(), schema.fields(), 0)
    }
    pub(crate) fn compatible_bytes(&self, schema: &Schema) -> bool {
        self.storage.validity().is_none()
            && schema.single_bytes().is_some()
            && self.fields().len() == 1
            && self
                .fields()
                .next()
                .is_some_and(|field| field.shape() == Some(crate::Shape::Bytes))
    }
    pub(crate) fn compatible_vector(&self, schema: &Schema) -> bool {
        if self.storage.validity().is_some() || self.fields().len() != 1 {
            return false;
        }
        let field = self.fields().next().expect("one field");
        if let Some(expected) = schema.single_primitive_sequence() {
            return field.sequence_primitive() == expected.sequence_primitive()
                && field.inner_dimensions() == expected.inner_dimensions();
        }
        schema.single_record_sequence().is_some_and(|expected| {
            field.element_shape() == Some(crate::Shape::Record)
                && field
                    .children()
                    .zip(expected.children())
                    .is_some_and(|(left, right)| compatible(left, right, 0))
        })
    }
    pub(crate) fn new_at(
        schema: &'a Schema,
        storage: &'a RecordStorage,
        node: usize,
        field_offset: isize,
    ) -> Self {
        Self {
            schema,
            storage,
            node,
            field_offset,
        }
    }
    pub fn fields(&self) -> crate::Fields {
        self.schema.fields_for(self.node)
    }
    #[inline]
    pub fn field_named(&self, name: &[u8]) -> Result<Option<FieldHandle>, Error> {
        Ok(self.schema.member_named(self.node, name))
    }
    pub fn column(&self, field: &FieldHandle) -> Result<crate::Column<'a>, Error> {
        if !self.schema.contains(self.node, field)
            || !self
                .storage
                .has_field(backing_index(field.index, self.field_offset))
        {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "foreign field or wrong record column scope",
                0,
                0,
            ));
        }
        crate::Column::from_record(self.schema, self.storage, field, self.field_offset)
    }
    pub fn row(&self, row: usize) -> Result<RecordView<'a>, Error> {
        if row >= self.storage.rows {
            return Err(invalid("record row out of bounds"));
        }
        if self
            .storage
            .validity()
            .is_some_and(|validity| validity[row] == 0)
        {
            return Err(invalid("optional record is absent"));
        }
        Ok(RecordView {
            schema: self.schema,
            storage: self.storage,
            node: self.node,
            row,
            field_offset: self.field_offset,
        })
    }
}
/// Manual Rust view mapping. The returned view borrows loaded storage, not a
/// temporary mapping binding. Mapping does not select a wire representation.
pub trait ValueMapping {
    type View<'a>;
    fn view<'a>(&self, value: RecordView<'a>) -> Result<Self::View<'a>, Error>;
}
fn invalid(context: &'static str) -> Error {
    Error::new(ErrorKind::InvalidRequest, context, 0, 0)
}
pub(crate) fn backing_index(index: usize, offset: isize) -> usize {
    index
        .checked_add_signed(offset)
        .expect("validated schema storage binding")
}

pub(crate) fn compatible(left: crate::Fields, right: crate::Fields, depth: usize) -> bool {
    compatible_at(left, right, depth, None)
}
fn compatible_at(
    left: crate::Fields,
    right: crate::Fields,
    depth: usize,
    mut offset: Option<i128>,
) -> bool {
    depth <= 64
        && left.len() == right.len()
        && left.zip(right).all(|(a, b)| {
            let difference = a.index as i128 - b.index as i128;
            let expected = *offset.get_or_insert(difference);
            difference == expected
                && a.name() == b.name()
                && a.shape() == b.shape()
                && a.dimensions() == b.dimensions()
                && a.sequence_primitive() == b.sequence_primitive()
                && a.inner_dimensions() == b.inner_dimensions()
                && a.element_shape() == b.element_shape()
                && match (a.children(), b.children()) {
                    (Some(a), Some(b)) => compatible_at(a, b, depth + 1, offset),
                    (None, None) => true,
                    _ => false,
                }
        })
}
