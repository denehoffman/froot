use crate::resources::BudgetArray;
use crate::{
    Error, ErrorKind, FieldHandle, MemoryBudget, PrimitiveType, Reservation, Schema, SourceClass,
};
use std::rc::Rc;
pub(crate) mod variable;
use variable::VariableColumns;
pub use variable::{BytesColumns, OptionalColumns, SequenceBuilder, SequenceColumns, SequenceView};

/// Native logical scalars; ordinary float bits are preserved without conversion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScalarValue {
    I32(i32),
    U32(u32),
    F64(f64),
}
impl ScalarValue {
    fn kind(self) -> PrimitiveType {
        match self {
            Self::I32(_) => PrimitiveType::I32,
            Self::U32(_) => PrimitiveType::U32,
            Self::F64(_) => PrimitiveType::F64,
        }
    }
}
#[derive(Clone, Copy, Default)]
struct ColumnOffset {
    kind: Option<PrimitiveType>,
    offset: usize,
}
/// Shared native structural columns, used for standalone records and event rows.
pub(crate) struct RecordStorage {
    rows: usize,
    columns: BudgetArray<ColumnOffset>,
    i32_values: BudgetArray<i32>,
    u32_values: BudgetArray<u32>,
    f64_values: BudgetArray<f64>,
    assigned: Option<crate::BudgetBuffer>,
    variables: Option<Box<VariableColumns>>,
}
impl RecordStorage {
    pub(crate) fn validate_row(&self, row: usize) -> Result<(), Error> {
        if let Some(validity) = self.validity() {
            match validity.as_slice()[row] {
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
        if (0..self.columns.as_slice().len()).any(|field| flags[field * self.rows + row] == 0) {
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
    fn new_node(
        budget: &MemoryBudget,
        schema: &Schema,
        node: usize,
        rows: usize,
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
        let (mut ni, mut nu, mut nf) = (0usize, 0usize, 0usize);
        for (index, column) in columns.as_mut_slice().iter_mut().enumerate() {
            if !schema.active_in(node, index) {
                continue;
            }
            let kind = schema.primitive_at(index);
            let offset = match kind {
                Some(PrimitiveType::I32) => {
                    let at = ni;
                    ni = ni.checked_add(rows).ok_or_else(overflow)?;
                    at
                }
                Some(PrimitiveType::U32) => {
                    let at = nu;
                    nu = nu.checked_add(rows).ok_or_else(overflow)?;
                    at
                }
                Some(PrimitiveType::F64) => {
                    let at = nf;
                    nf = nf.checked_add(rows).ok_or_else(overflow)?;
                    at
                }
                None => 0,
            };
            *column = ColumnOffset { kind, offset };
        }
        let mut assigned = budget.allocate_buffer(
            schema
                .field_count()
                .checked_mul(rows)
                .ok_or_else(overflow)?,
        )?;
        for index in 0..schema.field_count() {
            if !schema.active_in(node, index) {
                assigned.as_mut_slice()[index * rows..(index + 1) * rows].fill(1);
            }
        }
        let variables = variable::columns(budget, schema, node, rows)?;
        Ok(Self {
            rows,
            columns,
            i32_values: BudgetArray::filled(budget, ni, 0, 0)?,
            u32_values: BudgetArray::filled(budget, nu, 0, 0)?,
            f64_values: BudgetArray::filled(budget, nf, 0., 0)?,
            assigned: Some(assigned),
            variables,
        })
    }
    fn mark(&mut self, field: usize, row: usize) -> Result<(), Error> {
        let slot = &mut self
            .assigned
            .as_mut()
            .expect("unpublished builder storage")
            .as_mut_slice()[field * self.rows + row];
        if *slot != 0 {
            return Err(invalid("duplicate record field assignment"));
        }
        *slot = 1;
        Ok(())
    }
    fn set(&mut self, field: usize, row: usize, value: ScalarValue) -> Result<(), Error> {
        self.mark(field, row)?;
        let column = self.columns.as_slice()[field];
        match value {
            ScalarValue::I32(v) => self.i32_values.as_mut_slice()[column.offset + row] = v,
            ScalarValue::U32(v) => self.u32_values.as_mut_slice()[column.offset + row] = v,
            ScalarValue::F64(v) => self.f64_values.as_mut_slice()[column.offset + row] = v,
        }
        Ok(())
    }
    fn scalar(&self, field: usize, row: usize) -> ScalarValue {
        let c = self.columns.as_slice()[field];
        match c.kind.expect("validated primitive column") {
            PrimitiveType::I32 => ScalarValue::I32(self.i32_values.as_slice()[c.offset + row]),
            PrimitiveType::U32 => ScalarValue::U32(self.u32_values.as_slice()[c.offset + row]),
            PrimitiveType::F64 => ScalarValue::F64(self.f64_values.as_slice()[c.offset + row]),
        }
    }
    pub(crate) fn i32_column(&self, field: usize) -> &[i32] {
        let c = self.columns.as_slice()[field];
        &self.i32_values.as_slice()[c.offset..c.offset + self.rows]
    }
    pub(crate) fn u32_column(&self, field: usize) -> &[u32] {
        let c = self.columns.as_slice()[field];
        &self.u32_values.as_slice()[c.offset..c.offset + self.rows]
    }
    pub(crate) fn f64_column(&self, field: usize) -> &[f64] {
        let c = self.columns.as_slice()[field];
        &self.f64_values.as_slice()[c.offset..c.offset + self.rows]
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
            .fields_for(self.node)
            .find(|f| f.name() == name)
            .ok_or_else(|| invalid("missing record builder field"))
    }
    pub(crate) fn compatible(&self, schema: &Schema) -> bool {
        compatible(self.schema.fields_for(self.node), schema.fields(), 0)
    }
    pub fn set(&mut self, name: &[u8], value: ScalarValue) -> Result<(), Error> {
        let field = self.field_named(name)?;
        if self.schema.primitive_at(field.index) != Some(value.kind()) {
            return Err(invalid("record primitive type mismatch"));
        }
        self.storage.set(field.index, self.row, value)
    }
    pub fn record(&mut self, name: &[u8]) -> Result<RecordBuilder<'_>, Error> {
        let field = self.field_named(name)?;
        if field.shape() != Some(crate::Shape::Record) {
            return Err(invalid("record builder requires a record field"));
        }
        let node = self
            .schema
            .child(field.index)
            .ok_or_else(|| invalid("record builder requires a record field"))?;
        self.storage.mark(field.index, self.row)?;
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
    for variable in storage.variables_mut().iter_mut().flatten() {
        variable.finish()?;
    }
    storage.assigned = None;
    if let Some(validity) = storage.validity_mut() {
        for value in validity.as_mut_slice() {
            *value -= 1;
        }
    }
    Ok(())
}

struct ObjectData {
    schema: Schema,
    source: SourceClass,
    slots: RecordStorage,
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
                _charge: charge,
            }),
        }
    }
    pub(crate) fn control_bytes() -> u64 {
        (std::mem::size_of::<ObjectData>() + 2 * std::mem::size_of::<usize>()) as u64
    }
    pub fn schema(&self) -> &Schema {
        &self.data.schema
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
    field_offset: usize,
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
            field_offset: self.field_offset + self.schema.record_start(self.node),
        }
    }
    pub(crate) fn compatible(&self, schema: &Schema) -> bool {
        compatible(self.fields(), schema.fields(), 0)
    }
    pub fn fields(&self) -> crate::Fields {
        self.schema.fields_for(self.node)
    }
    pub fn field_named(&self, name: &[u8]) -> Result<Option<FieldHandle>, Error> {
        Ok(self.fields().find(|f| f.name() == name))
    }
    fn check(&self, field: &FieldHandle) -> Result<(), Error> {
        if !self.schema.contains(self.node, field) {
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
    pub fn scalar(&self, field: &FieldHandle) -> Result<ScalarValue, Error> {
        self.check(field)?;
        if self.schema.primitive_at(field.index).is_none() {
            return Err(invalid("value is not a primitive"));
        }
        Ok(self
            .storage
            .scalar(self.field_offset + field.index, self.row))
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
    field_offset: usize,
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
    pub(crate) fn new_at(
        schema: &'a Schema,
        storage: &'a RecordStorage,
        node: usize,
        field_offset: usize,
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
    pub fn field_named(&self, name: &[u8]) -> Result<Option<FieldHandle>, Error> {
        Ok(self.fields().find(|f| f.name() == name))
    }
    pub fn column(&self, field: &FieldHandle) -> Result<crate::Column<'a>, Error> {
        if !self.schema.contains(self.node, field) {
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
            .is_some_and(|validity| validity.as_slice()[row] == 0)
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
                && a.element_shape() == b.element_shape()
                && match (a.children(), b.children()) {
                    (Some(a), Some(b)) => compatible_at(a, b, depth + 1, offset),
                    (None, None) => true,
                    _ => false,
                }
        })
}
