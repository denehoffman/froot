use crate::{Column, Error, ErrorKind, EventBatch, FieldHandle, PrimitiveType, RecordView, Schema};
use std::{iter::FusedIterator, ops::Range};

pub(crate) const BATCH_ROWS: usize = 1024;
pub(crate) const BATCH_BYTES: usize = 1024 * 1024;

pub(crate) fn named_field(schema: &Schema, name: &[u8]) -> Result<FieldHandle, Error> {
    schema.field_named(name)?.ok_or_else(|| {
        Error::codec(
            ErrorKind::InvalidRequest,
            "stored name not found in selection",
        )
    })
}

mod sealed {
    pub trait Sealed {}
}

/// A native scalar read with its exact stored type. Implemented for Boolean,
/// fixed-width integers, and 32- and 64-bit floating-point numbers.
pub trait Scalar: sealed::Sealed + Copy {
    const TYPE: PrimitiveType;

    #[doc(hidden)]
    fn column(column: Column<'_>) -> Result<&[Self], Error>;
}

macro_rules! scalars {
    ($($ty:ty => $kind:ident, $method:ident);+ $(;)?) => {$(
        impl sealed::Sealed for $ty {}
        impl Scalar for $ty {
            const TYPE: PrimitiveType = PrimitiveType::$kind;

            fn column(column: Column<'_>) -> Result<&[Self], Error> {
                column.$method()
            }
        }
    )+};
}

scalars! {
    bool => Bool, as_bool;
    i8 => I8, as_i8;
    u8 => U8, as_u8;
    i16 => I16, as_i16;
    u16 => U16, as_u16;
    i32 => I32, as_i32;
    u32 => U32, as_u32;
    i64 => I64, as_i64;
    u64 => U64, as_u64;
    f32 => F32, as_f32;
    f64 => F64, as_f64;
}

/// A row retaining its decoded batch. It can outlive the reader and file.
pub struct ScanRow {
    batch: EventBatch,
    index: usize,
}

impl ScanRow {
    /// The original, zero-based dataset entry number.
    pub fn entry(&self) -> u64 {
        self.batch.entry_range().start + self.index as u64
    }

    /// Read a selected scalar by its literal stored name.
    pub fn get<T: Scalar>(&self, name: impl AsRef<[u8]>) -> Result<T, Error> {
        let field = named_field(self.batch.schema(), name.as_ref())?;
        self.scalar(&field)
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

    /// Borrow the checked structural view of this row.
    pub fn view(&self) -> crate::EventRow<'_> {
        self.batch.row(self.index).expect("validated scan row")
    }

    fn scalar<T: Scalar>(&self, field: &FieldHandle) -> Result<T, Error> {
        Ok(T::column(self.batch.column(field)?)?[self.index])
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

/// An owned batch of one native branch or field.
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

    /// The exact typed values in this batch.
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
