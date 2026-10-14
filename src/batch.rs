use crate::resources::BudgetArray;
use crate::{Error, ErrorKind, FieldHandle, MemoryBudget, Reservation};
use std::{ops::Range, rc::Rc};

struct BatchData {
    field: FieldHandle,
    start: u64,
    values: BudgetArray<i32>,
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
        values: BudgetArray<i32>,
        charge: Reservation,
    ) -> Self {
        Self {
            data: Rc::new(BatchData {
                field,
                start,
                values,
                _charge: charge,
            }),
        }
    }
    pub fn len(&self) -> usize {
        self.data.values.as_slice().len()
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
        Ok(Column {
            values: self.data.values.as_slice(),
        })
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
pub struct Column<'a> {
    values: &'a [i32],
}
impl<'a> Column<'a> {
    pub fn as_i32(&self) -> Result<&'a [i32], Error> {
        Ok(self.values)
    }
}

/// Lightweight checked access borrowing the same storage as bulk columns.
pub struct EventRow<'a> {
    batch: &'a EventBatch,
    index: usize,
}
impl EventRow<'_> {
    pub fn entry(&self) -> u64 {
        self.batch.data.start + self.index as u64
    }
    pub fn i32(&self, field: &FieldHandle) -> Result<i32, Error> {
        Ok(self.batch.column(field)?.as_i32()?[self.index])
    }
}
