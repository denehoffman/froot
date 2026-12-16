use crate::{Column, Error, ErrorKind, EventBatch, FieldHandle, RecordView, Scalar, Schema};
use std::{iter::FusedIterator, ops::Range};

pub(crate) const BATCH_ROWS: usize = 1024;
pub(crate) const BATCH_BYTES: usize = 1024 * 1024;

#[inline]
pub(crate) fn named_field(schema: &Schema, name: &[u8]) -> Result<FieldHandle, Error> {
    schema.field_named(name)?.ok_or_else(|| {
        Error::codec(
            ErrorKind::InvalidRequest,
            "stored name not found in selection",
        )
    })
}

/// One entry in a TTree or RNTuple scan.
///
/// A row keeps its whole batch alive, even after the file closes. To keep
/// only a few numbers, copy them out with [`get`](Self::get).
pub struct ScanRow {
    batch: EventBatch,
    index: usize,
}

impl ScanRow {
    /// The original, zero-based dataset entry number.
    pub fn entry(&self) -> u64 {
        self.batch.entry_range().start + self.index as u64
    }

    /// Read a scalar by name. `T` must match the stored type exactly.
    ///
    /// For example, `row.get::<i32>("run")?` reads a signed 32-bit run number.
    /// A missing field or a different type returns an error.
    #[inline]
    pub fn get<T: Scalar>(&self, name: impl AsRef<[u8]>) -> Result<T, Error> {
        let field = named_field(self.batch.schema(), name.as_ref())?;
        Ok(T::column(self.batch.column(&field)?)?[self.index])
    }

    /// Borrow a selected record such as a fixed multi-leaf branch.
    pub fn record(&self, name: impl AsRef<[u8]>) -> Result<RecordView<'_>, Error> {
        let field = named_field(self.batch.schema(), name.as_ref())?;
        self.view().record(&field)
    }

    /// The selected schema, including nested members.
    pub fn schema(&self) -> &Schema {
        self.batch.schema()
    }

    /// Borrow this entry as an [`EventRow`](crate::EventRow) to access fields by handle.
    pub fn view(&self) -> crate::EventRow<'_> {
        self.batch.row(self.index).expect("validated scan row")
    }

    pub(crate) fn scalar_slice(
        &self,
        field: &FieldHandle,
    ) -> Result<crate::PrimitiveSlice<'_>, Error> {
        Ok(self
            .batch
            .column(field)?
            .as_primitive()?
            .range(self.index..self.index + 1))
    }

    pub(crate) fn column_at(&self, field: &FieldHandle) -> Result<(Column<'_>, usize), Error> {
        Ok((self.batch.column(field)?, self.index))
    }
}

/// A fallible iterator over the rows in a dataset scan.
pub struct Rows<I> {
    batches: I,
    batch: Option<EventBatch>,
    index: usize,
}

impl<I> Rows<I> {
    pub(crate) fn new(batches: I) -> Self {
        Self {
            batches,
            batch: None,
            index: 0,
        }
    }
}

impl<I, B> Iterator for Rows<I>
where
    I: Iterator<Item = Result<B, Error>>,
    B: Into<EventBatch>,
{
    type Item = Result<ScanRow, Error>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(batch) = &self.batch
                && self.index < batch.len()
            {
                let index = self.index;
                self.index += 1;
                return Some(Ok(ScanRow {
                    batch: batch.clone(),
                    index,
                }));
            }
            // Release the exhausted storage before asking the owner for more.
            self.batch = None;
            self.batch = Some(match self.batches.next()? {
                Ok(batch) => batch.into(),
                Err(error) => return Some(Err(error)),
            });
            self.index = 0;
        }
    }
}

impl<I, B> FusedIterator for Rows<I>
where
    I: FusedIterator<Item = Result<B, Error>>,
    B: Into<EventBatch>,
{
}

/// Values from one scalar branch or field, with their original entry range.
pub struct ScalarBatch<T> {
    owner: EventBatch,
    values: *const [T],
}

impl<T: Scalar> ScalarBatch<T> {
    pub(crate) fn new(batch: EventBatch) -> Result<Self, Error> {
        let values = T::column(batch.column(batch.field())?)? as *const [T];
        Ok(Self {
            owner: batch,
            values,
        })
    }

    /// Borrow all values in entry order.
    pub fn as_slice(&self) -> &[T] {
        // SAFETY: construction checks the slice type. The immutable allocation
        // behind the slice remains in the retained EventBatch for this borrow.
        unsafe { &*self.values }
    }

    /// Original dataset entries covered by the slice.
    pub fn entry_range(&self) -> Range<u64> {
        self.owner.entry_range()
    }
}

/// A fallible iterator over the scalar values of a single branch or field.
pub struct ScalarValues<T, I> {
    batches: Result<I, Option<Error>>,
    batch: Option<ScalarBatch<T>>,
    index: usize,
}

impl<T, I> ScalarValues<T, I> {
    pub(crate) fn new(batches: Result<I, Error>) -> Self {
        Self {
            batches: batches.map_err(Some),
            batch: None,
            index: 0,
        }
    }
}

impl<T, I, B> Iterator for ScalarValues<T, I>
where
    T: Scalar,
    I: Iterator<Item = Result<B, Error>>,
    B: Into<EventBatch>,
{
    type Item = Result<T, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let batches = match &mut self.batches {
            Ok(batches) => batches,
            Err(error) => return error.take().map(Err),
        };
        loop {
            if let Some(value) = self
                .batch
                .as_ref()
                .and_then(|batch| batch.as_slice().get(self.index))
            {
                self.index += 1;
                return Some(Ok(*value));
            }
            self.batch = None;
            match batches
                .next()?
                .and_then(|batch| ScalarBatch::new(batch.into()))
            {
                Ok(batch) => {
                    self.batch = Some(batch);
                    self.index = 0;
                }
                Err(error) => {
                    self.batches = Err(None);
                    return Some(Err(error));
                }
            }
        }
    }
}
