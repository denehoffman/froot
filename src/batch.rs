use crate::PrimitiveSlice;
pub(crate) use crate::primitive::PrimitiveColumn as BatchScalar;
use crate::{Error, ErrorKind, FieldHandle, MemoryBudget, Reservation};
use std::{ops::Range, rc::Rc};

pub(crate) fn fit_batch<T>(
    range: Range<u64>,
    cap: usize,
    mut decode: impl FnMut(usize) -> Result<T, Error>,
) -> (usize, Result<T, Error>) {
    let mut count = cap.min(usize::try_from(range.end - range.start).unwrap_or(usize::MAX));
    loop {
        match decode(count) {
            Err(error) if error.kind == ErrorKind::ResourceLimit && count > 1 => count /= 2,
            result => return (count, result),
        }
    }
}

pub(crate) mod primitive_sequence;
use primitive_sequence::PrimitiveSequenceStorage;
pub use primitive_sequence::{PrimitiveSequenceColumns, PrimitiveSequenceView};

enum BatchValues {
    Entries,
    Projection(crate::resources::BudgetArray<Option<EventBatch>>),
    Primitive(BatchScalar),
    Bytes {
        offsets: crate::resources::BudgetArray<usize>,
        bytes: crate::BudgetBuffer,
    },
    PrimitiveSequence {
        values: PrimitiveSequenceStorage,
        discovery: FieldHandle,
    },
    Record {
        storage: crate::value::RecordStorage,
        source: Option<crate::SourceClass>,
        discovery: FieldHandle,
    },
}
enum BatchSchema {
    Selected(FieldHandle),
    Entries(crate::Schema),
}
struct BatchData {
    schema: BatchSchema,
    start: u64,
    values: BatchValues,
    rows: usize,
    _charge: Reservation,
}
/// Immutable decoded values with original dataset entry coordinates. Clones
/// share the charged storage and never retain a file/source dependency.
#[derive(Clone)]
pub struct EventBatch {
    data: Rc<BatchData>,
}
impl EventBatch {
    pub(crate) fn retain_record_members(
        mut self,
        field: &FieldHandle,
        sources: &[usize],
    ) -> Result<Self, Error> {
        let data = Rc::get_mut(&mut self.data).expect("unpublished enclosing batch");
        let BatchValues::Record { storage, .. } = &mut data.values else {
            unreachable!("member selection requires structural storage")
        };
        storage.retain_members(field.schema(), sources)?;
        data.schema = BatchSchema::Selected(field.clone());
        Ok(self)
    }

    pub(crate) fn control_bytes() -> u64 {
        (std::mem::size_of::<BatchData>() + 2 * std::mem::size_of::<usize>()) as u64
    }
    pub(crate) fn new(
        field: FieldHandle,
        start: u64,
        values: BatchScalar,
        charge: Reservation,
    ) -> Self {
        let elements = field.dimensions().map_or(1, |axes| axes.iter().product());
        Self {
            data: Rc::new(BatchData {
                schema: BatchSchema::Selected(field),
                start,
                rows: values.view().len() / elements,
                values: BatchValues::Primitive(values),
                _charge: charge,
            }),
        }
    }
    pub(crate) fn primitive_sequence(
        field: FieldHandle,
        discovery: FieldHandle,
        start: u64,
        offsets: crate::resources::BudgetArray<usize>,
        values: BatchScalar,
        charge: Reservation,
    ) -> Self {
        let rows = offsets.as_slice().len() - 1;
        let elements = field.schema().dimensions_at(field.index).iter().product();
        Self {
            data: Rc::new(BatchData {
                schema: BatchSchema::Selected(field),
                start,
                rows,
                _charge: charge,
                values: BatchValues::PrimitiveSequence {
                    values: PrimitiveSequenceStorage::from_parts(offsets, values, elements),
                    discovery,
                },
            }),
        }
    }

    pub(crate) fn bytes(
        field: FieldHandle,
        start: u64,
        offsets: crate::resources::BudgetArray<usize>,
        bytes: crate::BudgetBuffer,
        charge: Reservation,
    ) -> Self {
        let rows = offsets.as_slice().len() - 1;
        Self {
            data: Rc::new(BatchData {
                schema: BatchSchema::Selected(field),
                start,
                values: BatchValues::Bytes { offsets, bytes },
                rows,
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
    /// The first field in selection order. Use the schema to inspect all fields.
    ///
    /// # Panics
    ///
    /// An entry-only batch has no field. Use [`first_field`](Self::first_field)
    /// when the dataset may have an empty schema.
    pub fn field(&self) -> &FieldHandle {
        self.first_field().expect("batch has no fields")
    }
    /// The first field in selection order, if the batch has any fields.
    pub fn first_field(&self) -> Option<&FieldHandle> {
        match &self.data.schema {
            BatchSchema::Selected(field) => Some(field),
            BatchSchema::Entries(_) => None,
        }
    }
    pub fn schema(&self) -> &crate::Schema {
        match &self.data.schema {
            BatchSchema::Selected(field) => field.schema(),
            BatchSchema::Entries(schema) => schema,
        }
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
    pub(crate) fn selected(&self, field: &FieldHandle) -> Result<&Self, Error> {
        let selected = match &self.data.values {
            BatchValues::Projection(columns) if self.schema().contains(0, field) => {
                columns.as_slice()[field.index].as_ref()
            }
            BatchValues::Projection(_) => None,
            _ => self
                .first_field()
                .is_some_and(|first| first.same(field))
                .then_some(self),
        };
        selected.ok_or_else(|| {
            Error::codec(
                ErrorKind::InvalidHandle,
                "field is foreign or unselected in this batch",
            )
        })
    }

    pub fn column(&self, field: &FieldHandle) -> Result<Column<'_>, Error> {
        let selected = self.selected(field)?;
        match &selected.data.values {
            BatchValues::Primitive(values) => Ok(Column {
                values: ColumnValues::from_primitive(selected.schema(), field, values.view()),
            }),
            BatchValues::Bytes { offsets, bytes } => Ok(Column {
                values: ColumnValues::Bytes(crate::BytesColumns::from_parts(
                    offsets.as_slice(),
                    bytes.as_slice(),
                )),
            }),
            BatchValues::PrimitiveSequence { values, .. } => Ok(Column {
                values: ColumnValues::PrimitiveSequence(
                    values.view(self.schema().dimensions_at(field.index)),
                ),
            }),
            BatchValues::Record { storage, .. } => {
                let selected_field = selected.field().index;
                let offset = match (
                    selected.schema().child(selected_field),
                    self.schema().child(field.index),
                ) {
                    (Some(source), Some(target)) => {
                        selected.schema().record_start(source) as isize
                            - self.schema().record_start(target) as isize
                    }
                    _ => 0,
                };
                Column::from_record_at(self.schema(), storage, field, selected_field, offset)
            }
            BatchValues::Projection(_) | BatchValues::Entries => {
                unreachable!("projection selections store individual columns")
            }
        }
    }
    /// Borrow the fields of a batch stored as one structural record scope.
    pub fn record_columns(&self) -> Result<crate::RecordColumns<'_>, Error> {
        match &self.data.values {
            BatchValues::Record { storage, .. } => {
                Ok(crate::RecordColumns::new_at(self.schema(), storage, 0, 0))
            }
            _ => Err(column_type()),
        }
    }
    pub fn source_class(&self) -> Option<&crate::SourceClass> {
        self.first_field()
            .and_then(|field| self.source_class_for(field).expect("first selected field"))
    }
    pub fn source_class_for(
        &self,
        field: &FieldHandle,
    ) -> Result<Option<&crate::SourceClass>, Error> {
        Ok(match &self.selected(field)?.data.values {
            BatchValues::Record { source, .. } => source.as_ref(),
            _ => None,
        })
    }
    /// The source of the first field. Panics when the batch has no fields.
    pub fn source_field(&self) -> &FieldHandle {
        self.source_field_for(self.field())
            .expect("first selected field")
    }
    pub fn source_field_for(&self, field: &FieldHandle) -> Result<&FieldHandle, Error> {
        let selected = self.selected(field)?;
        Ok(match &selected.data.values {
            BatchValues::Record { discovery, .. }
            | BatchValues::PrimitiveSequence { discovery, .. } => discovery,
            _ => selected.field(),
        })
    }
    pub(crate) fn projection(
        field: FieldHandle,
        start: u64,
        rows: usize,
        columns: crate::resources::BudgetArray<Option<Self>>,
        charge: Reservation,
    ) -> Self {
        Self {
            data: Rc::new(BatchData {
                schema: BatchSchema::Selected(field),
                start,
                rows,
                values: BatchValues::Projection(columns),
                _charge: charge,
            }),
        }
    }
    pub(crate) fn entry_only(
        schema: crate::Schema,
        start: u64,
        rows: usize,
        charge: Reservation,
    ) -> Self {
        debug_assert!(schema.is_empty());
        Self {
            data: Rc::new(BatchData {
                schema: BatchSchema::Entries(schema),
                start,
                rows,
                values: BatchValues::Entries,
                _charge: charge,
            }),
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
        Self::structural(field, discovery, Some(source), start, rows, storage, charge)
    }
    pub(crate) fn structural(
        field: FieldHandle,
        discovery: FieldHandle,
        source: Option<crate::SourceClass>,
        start: u64,
        rows: usize,
        storage: crate::value::RecordStorage,
        charge: Reservation,
    ) -> Self {
        Self {
            data: Rc::new(BatchData {
                schema: BatchSchema::Selected(field),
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
    FixedArray(FixedArrayColumns<'a>),
    PrimitiveSequence(PrimitiveSequenceColumns<'a>),
    Record(crate::RecordColumns<'a>),
    Bytes(crate::BytesColumns<'a>),
    Sequence(crate::SequenceColumns<'a>),
    Optional(crate::ChoiceColumns<'a>),
    Variant(crate::ChoiceColumns<'a>),
}
impl<'a> ColumnValues<'a> {
    fn from_primitive(
        schema: &'a crate::Schema,
        field: &FieldHandle,
        values: PrimitiveSlice<'a>,
    ) -> Self {
        if matches!(field.shape(), Some(crate::Shape::FixedArray(_))) {
            let dimensions = schema.dimensions_at(field.index);
            Self::FixedArray(FixedArrayColumns {
                dimensions,
                values,
                per_row: dimensions.iter().product(),
            })
        } else {
            Self::Primitive(values)
        }
    }
}
/// A borrowed column from an event batch with checked access to its stored shape.
pub struct Column<'a> {
    values: ColumnValues<'a>,
}
impl<'a> Column<'a> {
    pub(crate) fn from_record(
        schema: &'a crate::Schema,
        storage: &'a crate::value::RecordStorage,
        field: &FieldHandle,
        offset: isize,
    ) -> Result<Self, Error> {
        Self::from_record_at(
            schema,
            storage,
            field,
            crate::value::backing_index(field.index, offset),
            offset,
        )
    }
    fn from_record_at(
        schema: &'a crate::Schema,
        storage: &'a crate::value::RecordStorage,
        field: &FieldHandle,
        backing_field: usize,
        offset: isize,
    ) -> Result<Self, Error> {
        use crate::Shape;
        let values = match field.shape() {
            Some(Shape::Primitive(_) | Shape::FixedArray(_)) => {
                ColumnValues::from_primitive(schema, field, storage.primitive_column(backing_field))
            }
            Some(Shape::Record) => ColumnValues::Record(crate::RecordColumns::new_at(
                schema,
                storage,
                schema.child(field.index).expect("validated record node"),
                offset,
            )),
            Some(Shape::Bytes) => {
                ColumnValues::Bytes(crate::value::variable::bytes(storage, backing_field)?)
            }
            Some(Shape::Sequence) if field.sequence_primitive().is_some() => {
                ColumnValues::PrimitiveSequence(crate::value::variable::primitive_sequence_at(
                    storage,
                    backing_field,
                    schema.dimensions_at(field.index),
                )?)
            }
            Some(Shape::Sequence) => ColumnValues::Sequence(crate::value::variable::sequence_at(
                schema,
                storage,
                field,
                backing_field,
                offset,
            )?),
            Some(Shape::Optional | Shape::Variant) => {
                let values =
                    crate::value::variable::choice(schema, storage, field, backing_field, offset)?;
                if field.shape() == Some(Shape::Optional) {
                    ColumnValues::Optional(values)
                } else {
                    ColumnValues::Variant(values)
                }
            }
            None => return Err(column_type()),
        };
        Ok(Self { values })
    }
    pub fn as_primitive(&self) -> Result<PrimitiveSlice<'a>, Error> {
        match self.values {
            ColumnValues::Primitive(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_optional(&self) -> Result<crate::ChoiceColumns<'a>, Error> {
        match self.values {
            ColumnValues::Optional(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_variant(&self) -> Result<crate::ChoiceColumns<'a>, Error> {
        match self.values {
            ColumnValues::Variant(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_primitive_sequence(&self) -> Result<PrimitiveSequenceColumns<'a>, Error> {
        match self.values {
            ColumnValues::PrimitiveSequence(values) => Ok(values),
            _ => Err(column_type()),
        }
    }
    pub fn as_fixed_array(&self) -> Result<FixedArrayColumns<'a>, Error> {
        match self.values {
            ColumnValues::FixedArray(values) => Ok(values),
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

/// Native row-major values of a fixed array, retaining its dimensions.
#[derive(Clone, Copy, Debug)]
pub struct FixedArrayView<'a> {
    dimensions: &'a [usize],
    values: PrimitiveSlice<'a>,
}

impl<'a> FixedArrayView<'a> {
    pub fn dimensions(&self) -> &'a [usize] {
        self.dimensions
    }
    pub fn values(&self) -> PrimitiveSlice<'a> {
        self.values
    }
}

/// A borrowed fixed-array column. Values are contiguous in entry order,
/// with the last dimension varying fastest within each entry.
#[derive(Clone, Copy, Debug)]
pub struct FixedArrayColumns<'a> {
    dimensions: &'a [usize],
    values: PrimitiveSlice<'a>,
    per_row: usize,
}

impl<'a> FixedArrayColumns<'a> {
    pub fn dimensions(&self) -> &'a [usize] {
        self.dimensions
    }
    pub fn values(&self) -> PrimitiveSlice<'a> {
        self.values
    }
    pub fn len(&self) -> usize {
        self.values.len() / self.per_row
    }
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
    pub fn row(&self, row: usize) -> Result<FixedArrayView<'a>, Error> {
        if row >= self.len() {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "fixed array row out of bounds",
            ));
        }
        Ok(FixedArrayView {
            dimensions: self.dimensions,
            values: self
                .values
                .range(row * self.per_row..(row + 1) * self.per_row),
        })
    }
}

/// Lightweight checked access borrowing the same storage as bulk columns.
pub struct EventRow<'a> {
    batch: &'a EventBatch,
    index: usize,
}
impl<'a> EventRow<'a> {
    pub fn choice(&self, field: &FieldHandle) -> Result<crate::ChoiceValue<'a>, Error> {
        let column = self.batch.column(field)?;
        match column.values {
            ColumnValues::Optional(values) | ColumnValues::Variant(values) => {
                values.row(self.index)
            }
            _ => Err(column_type()),
        }
    }
    pub fn bytes(&self, field: &FieldHandle) -> Result<&'a [u8], Error> {
        self.batch.column(field)?.as_bytes()?.row(self.index)
    }

    pub fn utf8(&self, field: &FieldHandle) -> Result<&'a str, Error> {
        crate::strings::utf8(self.bytes(field)?)
    }

    pub fn primitive_sequence(
        &self,
        field: &FieldHandle,
    ) -> Result<PrimitiveSequenceView<'a>, Error> {
        self.batch
            .column(field)?
            .as_primitive_sequence()?
            .row(self.index)
    }
    pub fn fixed_array(&self, field: &FieldHandle) -> Result<FixedArrayView<'a>, Error> {
        self.batch.column(field)?.as_fixed_array()?.row(self.index)
    }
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
