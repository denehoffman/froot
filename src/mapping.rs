//! Bind application views to checked batches and map user input to output fields.
//!
//! [`EventMapping`] projects a batch into typed views. [`ValueMapping`] works
//! with a structural value. [`WriterInputMapping`] binds data for writing.

pub use crate::value::ValueMapping;
pub use crate::writer::{WriterInput, WriterInputMapping};

use crate::{Error, ErrorKind, EventBatch, FieldHandle, MemoryBudget, ReadContext};
use std::{iter::FusedIterator, ops::Range};

/// An application view of one prepared logical field, independent of its ROOT
/// encoding. Implementations may be sequential and need not be Send or Sync.
///
/// `bind` resolves names and checks logical shapes once. `bind_batch` checks all
/// required columns and any value-level constraints before ordinary iteration.
/// `view` is called only for in-range rows and should use those validated columns.
/// Incorrect application mappings may still panic; this is a safe Rust trait.
///
/// Views borrow batch storage, never the temporary binding or column wrapper.
/// Bulk columns must use checked public accessors; a record is not a native
/// slice of an application struct. Mapping-owned allocations are the caller's
/// responsibility, just as with other cooperating public extensions.
pub trait EventMapping {
    type Binding;
    type Columns<'batch>;
    type View<'batch>;

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error>;
    fn bind_batch<'batch>(
        binding: &Self::Binding,
        batch: &'batch EventBatch,
    ) -> Result<Self::Columns<'batch>, Error>;
    fn view<'batch>(columns: &Self::Columns<'batch>, row: usize) -> Self::View<'batch>;
}

/// Frozen application binding for a prepared selection. It owns its checked
/// field identity and does not borrow the reader, plan, or application request.
pub struct PreparedMapping<M: EventMapping> {
    field: FieldHandle,
    binding: M::Binding,
    context: ReadContext,
    budget: MemoryBudget,
}
impl<M: EventMapping> PreparedMapping<M> {
    pub(crate) fn new(
        field: &FieldHandle,
        context: ReadContext,
        budget: MemoryBudget,
    ) -> Result<Self, Error> {
        let binding = M::bind(field).map_err(|mut error| {
            error.read_context = Some(context.clone());
            error
        })?;
        Ok(Self {
            binding,
            field: field.clone(),
            context,
            budget,
        })
    }
    pub fn field(&self) -> &FieldHandle {
        &self.field
    }
}

impl EventBatch {
    /// Validate a prepared application mapping once against this immutable
    /// batch. Failure leaves the source batch available for dynamic access or
    /// another mapping. Returned views borrow only this batch.
    ///
    /// A row cannot escape its owning batch:
    /// ```compile_fail
    /// use froot::{EventBatch, EventMapping, PreparedMapping};
    /// fn escape<'a, M: EventMapping>(
    ///     batch: EventBatch, mapping: &PreparedMapping<M>,
    /// ) -> M::View<'a> {
    ///     batch.view_as(mapping).unwrap().row(0).unwrap()
    /// }
    /// ```
    pub fn view_as<M: EventMapping>(
        &self,
        mapping: &PreparedMapping<M>,
    ) -> Result<TypedBatch<'_, M>, Error> {
        if self.selected(&mapping.field).is_err() {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "mapping belongs to another schema or selection",
                0,
                0,
            ));
        }
        let columns = M::bind_batch(&mapping.binding, self).map_err(|mut error| {
            error.read_context = Some(ReadContext {
                entries: Some(self.entry_range()),
                accounting: mapping.budget.snapshot(),
                ..mapping.context.clone()
            });
            error
        })?;
        Ok(TypedBatch {
            columns,
            start: self.entry_range().start,
            len: self.len(),
            context: mapping.context.clone(),
            budget: mapping.budget.clone(),
        })
    }
}

/// Validated typed columns over retained batch storage. This wrapper does not
/// own the payload; rows can survive its destruction while the batch is alive.
pub struct TypedBatch<'batch, M: EventMapping> {
    columns: M::Columns<'batch>,
    start: u64,
    len: usize,
    context: ReadContext,
    budget: MemoryBudget,
}
impl<'batch, M: EventMapping> TypedBatch<'batch, M> {
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn entry_range(&self) -> Range<u64> {
        self.start..self.start + self.len as u64
    }
    pub fn columns(&self) -> &M::Columns<'batch> {
        &self.columns
    }
    pub fn row(&self, row: usize) -> Result<M::View<'batch>, Error> {
        if row >= self.len {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "typed batch row out of bounds",
                0,
                0,
            ));
        }
        Ok(M::view(&self.columns, row))
    }
    pub fn rows(&self) -> TypedRows<'_, 'batch, M> {
        TypedRows {
            batch: self,
            next: 0,
        }
    }

    /// Convert borrowed rows on demand. Each failed conversion carries its
    /// source entry, and the batch stays available for other views.
    pub fn try_map_rows<T>(
        &self,
        mut convert: impl FnMut(M::View<'batch>) -> Result<T, Error>,
    ) -> impl ExactSizeIterator<Item = Result<T, Error>> {
        self.rows().enumerate().map(move |(row, view)| {
            convert(view).map_err(|mut error| {
                error.read_context.get_or_insert_with(|| {
                    let entry = self.start + row as u64;
                    ReadContext {
                        field_index: None,
                        entries: Some(entry..entry + 1),
                        accounting: self.budget.snapshot(),
                        ..self.context.clone()
                    }
                });
                error
            })
        })
    }
}

/// Ordinary row iteration after successful batch binding. Multiple returned
/// views can remain live together and borrow the original batch storage.
pub struct TypedRows<'view, 'batch, M: EventMapping> {
    batch: &'view TypedBatch<'batch, M>,
    next: usize,
}
impl<'batch, M: EventMapping> Iterator for TypedRows<'_, 'batch, M> {
    type Item = M::View<'batch>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.next == self.batch.len {
            return None;
        }
        let row = self.next;
        self.next += 1;
        Some(M::view(&self.batch.columns, row))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.batch.len - self.next;
        (remaining, Some(remaining))
    }
}
impl<M: EventMapping> ExactSizeIterator for TypedRows<'_, '_, M> {}
impl<M: EventMapping> FusedIterator for TypedRows<'_, '_, M> {}
