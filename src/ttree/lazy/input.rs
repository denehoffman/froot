//! The same writer preflight and object encoders handle eager and lazy rows.
use super::*;
use crate::{PrimitiveSlice, RecordView, ScanRow};

/// A complete row accepted by `TreeSkim::append`.
pub trait TreeRow: Sealed {}

pub trait Sealed {
    fn input_schema(&self) -> &Schema;
    fn input_values(&self, field: &FieldHandle) -> Result<PrimitiveSlice<'_>, Error>;
    fn input_record(&self, field: &FieldHandle) -> Result<RecordView<'_>, Error>;
}

impl TreeRow for ScanRow {}
impl Sealed for ScanRow {
    fn input_schema(&self) -> &Schema {
        self.schema()
    }
    fn input_values(&self, field: &FieldHandle) -> Result<PrimitiveSlice<'_>, Error> {
        match field.shape() {
            Some(Shape::FixedArray(_)) => Ok(self.view().fixed_array(field)?.values()),
            Some(Shape::Sequence) => Ok(self.view().primitive_sequence(field)?.values()),
            _ => self.scalar_slice(field),
        }
    }
    fn input_record(&self, field: &FieldHandle) -> Result<RecordView<'_>, Error> {
        self.view().record(field)
    }
}

impl<S: ByteSource> LazyRow<'_, S> {
    // Keep borrowed values alive independently of the current basket.
    // Allocation is deferred until a borrow or writer preflight needs it.
    pub(super) fn column(&self, field: &FieldHandle) -> Result<&Value, Error> {
        if !self.schema().contains(0, field) {
            return Err(Error::codec(ErrorKind::InvalidHandle, "foreign skim field"));
        }
        if self.materialized.get().is_none() {
            let budget = self.plan.source.tree.file.memory_budget();
            let mut columns = BudgetArray::empty_slots(&budget, self.schema().len())?;
            for column in columns.as_mut_slice() {
                *column = Some(OnceCell::new());
            }
            let _ = self.materialized.set(columns);
        }
        let slot = self.materialized.get().expect("row columns").as_slice()[field.index]
            .as_ref()
            .expect("field cell");
        if slot.get().is_none() {
            let _ = slot.set(self.resolve(field.index, None)?);
        }
        Ok(slot.get().expect("resolved column"))
    }
}
impl<S: ByteSource> TreeRow for LazyRow<'_, S> {}
impl<S: ByteSource> Sealed for LazyRow<'_, S> {
    fn input_schema(&self) -> &Schema {
        self.schema()
    }
    fn input_values(&self, field: &FieldHandle) -> Result<PrimitiveSlice<'_>, Error> {
        self.column(field)?.values()
    }
    fn input_record(&self, field: &FieldHandle) -> Result<RecordView<'_>, Error> {
        self.column(field)?.record()
    }
}
