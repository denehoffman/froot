use crate::PrimitiveSlice;
pub(crate) use crate::primitive::PrimitiveColumn as BatchScalar;
use crate::{Error, ErrorKind, FieldHandle, MemoryBudget, Reservation};
use std::{ops::Range, rc::Rc};

enum BatchValues {
    Scalar(BatchScalar),
    Record {
        storage: crate::value::RecordStorage,
        source: crate::SourceClass,
        discovery: FieldHandle,
    },
}
struct BatchData {
    field: FieldHandle,
    start: u64,
    values: BatchValues,
    rows: usize,
    _charge: Reservation,
}
/// Immutable decoded values with original dataset entry coordinates. Clones
/// share one charged allocation and never retain a file/source dependency.
#[derive(Clone)]
pub struct EventBatch {
    data: Rc<BatchData>,
}
impl EventBatch {
    pub(crate) fn control_bytes() -> u64 {
        (std::mem::size_of::<BatchData>() + 2 * std::mem::size_of::<usize>()) as u64
    }
    pub(crate) fn new(
        field: FieldHandle,
        start: u64,
        values: BatchScalar,
        charge: Reservation,
    ) -> Self {
        Self {
            data: Rc::new(BatchData {
                field,
                start,
                rows: values.view().len(),
                values: BatchValues::Scalar(values),
                _charge: charge,
            }),
        }
    }
    pub fn len(&self) -> usize {
        self.data.rows
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn field(&self) -> &FieldHandle {
        &self.data.field
    }
    pub fn schema(&self) -> &crate::Schema {
        self.data.field.schema()
    }
    pub fn entry_range(&self) -> Range<u64> {
        self.data.start..self.data.start + self.len() as u64
    }
    pub fn entry_at(&self, row: usize) -> Result<u64, Error> {
        if row >= self.len() {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "batch row out of bounds",
                0,
                0,
            ));
        }
        Ok(self.data.start + row as u64)
    }
    pub fn column(&self, field: &FieldHandle) -> Result<Column<'_>, Error> {
        if !self.data.field.same(field) {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "field is foreign or unselected in this batch",
                0,
                0,
            ));
        }
        match &self.data.values {
            BatchValues::Scalar(values) => Ok(Column {
                values: ColumnValues::Primitive(values.view()),
            }),
            BatchValues::Record { storage, .. } => {
                Column::from_record(self.schema(), storage, field, 0)
            }
        }
    }
    pub fn source_class(&self) -> Option<&crate::SourceClass> {
        match &self.data.values {
            BatchValues::Record { source, .. } => Some(source),
            _ => None,
        }
    }
    pub fn source_field(&self) -> &FieldHandle {
        match &self.data.values {
            BatchValues::Record { discovery, .. } => discovery,
            _ => self.field(),
        }
    }
    pub(crate) fn records(
        field: FieldHandle,
        discovery: FieldHandle,
        source: crate::SourceClass,
        start: u64,
        rows: usize,
        storage: crate::value::RecordStorage,
        charge: Reservation,
    ) -> Self {
        Self {
            data: Rc::new(BatchData {
                field,
                start,
                rows,
                values: BatchValues::Record {
                    storage,
                    source,
                    discovery,
                },
                _charge: charge,
            }),
        }
    }
    pub fn row(&self, index: usize) -> Result<EventRow<'_>, Error> {
        self.entry_at(index)?;
        Ok(EventRow { batch: self, index })
    }
    pub(crate) fn reserve_control(budget: &MemoryBudget) -> Result<Reservation, Error> {
        budget.reserve(Self::control_bytes())
    }
}
/// A borrowed dynamic column over immutable batch-owned native storage.
enum ColumnValues<'a> {
    Primitive(PrimitiveSlice<'a>),
    Record(crate::RecordColumns<'a>),
    Bytes(crate::BytesColumns<'a>),
    Sequence(crate::SequenceColumns<'a>),
}
pub struct Column<'a> {
    values: ColumnValues<'a>,
}
impl<'a> Column<'a> {
    pub(crate) fn from_record(
        schema: &'a crate::Schema,
        storage: &'a crate::value::RecordStorage,
        field: &FieldHandle,
        offset: usize,
    ) -> Result<Self, Error> {
        use crate::Shape;
        let values = match field.shape() {
            Some(Shape::Primitive(_)) => {
                ColumnValues::Primitive(storage.primitive_column(field.index + offset))
            }
            Some(Shape::Record) => ColumnValues::Record(crate::RecordColumns::new_at(
                schema,
                storage,
                schema.child(field.index).expect("validated record node"),
                offset,
            )),
            Some(Shape::Bytes) => ColumnValues::Bytes(crate::value::variable::bytes(
                storage,
                field.index + offset,
            )?),
            Some(Shape::Sequence) => ColumnValues::Sequence(crate::value::variable::sequence(
                schema, storage, field, offset,
            )?),
            Some(Shape::Optional) | None => return Err(column_type()),
        };
        Ok(Self { values })
    }
    pub fn as_primitive(&self) -> Result<PrimitiveSlice<'a>, Error> {
        match self.values {
            ColumnValues::Primitive(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_bool(&self) -> Result<&'a [bool], Error> {
        match self.as_primitive()? {
            PrimitiveSlice::Bool(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_i8(&self) -> Result<&'a [i8], Error> {
        match self.as_primitive()? {
            PrimitiveSlice::I8(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_u8(&self) -> Result<&'a [u8], Error> {
        match self.as_primitive()? {
            PrimitiveSlice::U8(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_i16(&self) -> Result<&'a [i16], Error> {
        match self.as_primitive()? {
            PrimitiveSlice::I16(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_u16(&self) -> Result<&'a [u16], Error> {
        match self.as_primitive()? {
            PrimitiveSlice::U16(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_i32(&self) -> Result<&'a [i32], Error> {
        match self.as_primitive()? {
            PrimitiveSlice::I32(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_u32(&self) -> Result<&'a [u32], Error> {
        match self.as_primitive()? {
            PrimitiveSlice::U32(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_i64(&self) -> Result<&'a [i64], Error> {
        match self.as_primitive()? {
            PrimitiveSlice::I64(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_u64(&self) -> Result<&'a [u64], Error> {
        match self.as_primitive()? {
            PrimitiveSlice::U64(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_f32(&self) -> Result<&'a [f32], Error> {
        match self.as_primitive()? {
            PrimitiveSlice::F32(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_f64(&self) -> Result<&'a [f64], Error> {
        match self.as_primitive()? {
            PrimitiveSlice::F64(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_record(&self) -> Result<crate::RecordColumns<'a>, Error> {
        match self.values {
            ColumnValues::Record(v) => Ok(v),
            _ => Err(column_type()),
        }
    }
    pub fn as_bytes(&self) -> Result<crate::BytesColumns<'a>, Error> {
        match self.values {
            ColumnValues::Bytes(value) => Ok(value),
            _ => Err(column_type()),
        }
    }
    pub fn as_sequence(&self) -> Result<crate::SequenceColumns<'a>, Error> {
        match self.values {
            ColumnValues::Sequence(value) => Ok(value),
            _ => Err(column_type()),
        }
    }
}
fn column_type() -> Error {
    Error::new(
        ErrorKind::InvalidRequest,
        "column logical type mismatch",
        0,
        0,
    )
}

/// Lightweight checked access borrowing the same storage as bulk columns.
pub struct EventRow<'a> {
    batch: &'a EventBatch,
    index: usize,
}
impl<'a> EventRow<'a> {
    pub fn record(&self, field: &FieldHandle) -> Result<crate::RecordView<'a>, Error> {
        self.batch.column(field)?.as_record()?.row(self.index)
    }
    pub fn entry(&self) -> u64 {
        self.batch.data.start + self.index as u64
    }
    pub fn scalar(&self, field: &FieldHandle) -> Result<crate::ScalarValue, Error> {
        self.batch
            .column(field)?
            .as_primitive()?
            .get(self.index)
            .ok_or_else(column_type)
    }
    pub fn bool(&self, field: &FieldHandle) -> Result<bool, Error> {
        Ok(self.batch.column(field)?.as_bool()?[self.index])
    }
    pub fn i8(&self, field: &FieldHandle) -> Result<i8, Error> {
        Ok(self.batch.column(field)?.as_i8()?[self.index])
    }
    pub fn u8(&self, field: &FieldHandle) -> Result<u8, Error> {
        Ok(self.batch.column(field)?.as_u8()?[self.index])
    }
    pub fn i16(&self, field: &FieldHandle) -> Result<i16, Error> {
        Ok(self.batch.column(field)?.as_i16()?[self.index])
    }
    pub fn u16(&self, field: &FieldHandle) -> Result<u16, Error> {
        Ok(self.batch.column(field)?.as_u16()?[self.index])
    }
    pub fn i32(&self, field: &FieldHandle) -> Result<i32, Error> {
        Ok(self.batch.column(field)?.as_i32()?[self.index])
    }
    pub fn u32(&self, field: &FieldHandle) -> Result<u32, Error> {
        Ok(self.batch.column(field)?.as_u32()?[self.index])
    }
    pub fn i64(&self, field: &FieldHandle) -> Result<i64, Error> {
        Ok(self.batch.column(field)?.as_i64()?[self.index])
    }
    pub fn u64(&self, field: &FieldHandle) -> Result<u64, Error> {
        Ok(self.batch.column(field)?.as_u64()?[self.index])
    }
    pub fn f32(&self, field: &FieldHandle) -> Result<f32, Error> {
        Ok(self.batch.column(field)?.as_f32()?[self.index])
    }
    pub fn f64(&self, field: &FieldHandle) -> Result<f64, Error> {
        Ok(self.batch.column(field)?.as_f64()?[self.index])
    }
}
