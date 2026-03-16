use std::marker::PhantomData;

use crate::selection::{Selection, SliceItem};
use crate::{BranchItem, Error, ErrorContext, ExpectedType, FormatErrorKind, FoundType, Result};

/// Lazy iterator over bounded-memory batches produced from a [`Selection`].
///
/// Each yielded [`Batch`] contains at most the configured number of entries
/// from the underlying selection.
#[derive(Debug)]
pub struct BatchIter {
    selection: Selection,
    entries_per_batch: usize,
}

impl BatchIter {
    pub(crate) fn new(selection: Selection, entries_per_batch: usize) -> Result<Self> {
        if entries_per_batch == 0 {
            return Err(Error::format(
                FormatErrorKind::InvalidLength {
                    field: "Selection::batches entries_per_batch",
                    value: 0,
                },
                ErrorContext::default(),
            ));
        }

        Ok(Self {
            selection,
            entries_per_batch,
        })
    }
}

impl Iterator for BatchIter {
    type Item = Result<Batch>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.selection.next_batch(self.entries_per_batch) {
            Ok(Some(batch)) => Some(Ok(batch)),
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let (_, remaining_entries_upper) = self.selection.size_hint();
        let Some(remaining_entries_upper) = remaining_entries_upper else {
            return (0, None);
        };
        if remaining_entries_upper == 0 {
            return (0, Some(0));
        }

        let remaining = self.selection.remaining_entries();
        let batches = remaining.saturating_add(self.entries_per_batch - 1) / self.entries_per_batch;
        (1, Some(batches))
    }

    fn nth(&mut self, n: usize) -> Option<Self::Item> {
        if self.selection.remaining_entries() == 0 {
            return None;
        }

        let skip_entries = n.saturating_mul(self.entries_per_batch);
        if let Err(error) = self.selection.advance_entries(skip_entries) {
            return Some(Err(error));
        }

        self.next()
    }
}

/// Owned bounded-memory batch of projected tree data.
///
/// `Batch` stores one chunk of projected columns in column-major form. Flat
/// primitive branches are exposed through [`Batch::column`], and count-based
/// jagged primitive branches are exposed through [`Batch::column_slice`].
/// String branches are exposed through [`Batch::column_str`].
#[derive(Debug)]
pub struct Batch {
    entry_start: u64,
    entry_count: usize,
    context: ErrorContext,
    columns: Vec<BatchColumn>,
}

impl Batch {
    pub(crate) fn new(
        entry_start: u64,
        entry_count: usize,
        context: ErrorContext,
        columns: Vec<BatchColumn>,
    ) -> Self {
        Self {
            entry_start,
            entry_count,
            context,
            columns,
        }
    }

    /// Returns the zero-based entry index of the first row in the batch.
    #[must_use]
    pub fn entry_start(&self) -> u64 {
        self.entry_start
    }

    /// Returns the number of entries stored in the batch.
    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.entry_count
    }

    /// Returns a typed view over a flat primitive or fixed-size array column.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.read::<froot::Tree>("Events")?;
    /// let mut batches = tree.select(["px", "arr"])?.batches(1024)?;
    /// let batch = batches.next().unwrap()?;
    ///
    /// let px = batch.column::<f32>("px")?;
    /// let arr = batch.column::<[i32; 2]>("arr")?;
    /// # let _ = (px, arr);
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn column<T>(&self, name: &str) -> Result<Column<'_, T>>
    where
        T: BranchItem,
    {
        let column = self.find_column(name)?;
        match &column.kind {
            BatchColumnKind::Flat { len, bytes }
                if column.type_name == T::root_type_name() && *len == T::len() =>
            {
                Ok(Column::new(bytes, self.entry_count))
            }
            _ => Err(self.schema_mismatch(column, T::expected_type())),
        }
    }

    /// Returns a borrowed jagged-column view for a selected count-based
    /// primitive branch.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.read::<froot::Tree>("Events")?;
    /// let mut batches = tree.select(["tracks_pt"])?.batches(1024)?;
    /// let batch = batches.next().unwrap()?;
    ///
    /// let tracks_pt = batch.column_slice::<f32>("tracks_pt")?;
    /// let first = tracks_pt.row(0).unwrap();
    /// # let _ = first;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn column_slice<T>(&self, name: &str) -> Result<JaggedColumn<'_, T>>
    where
        T: SliceItem,
    {
        let column = self.find_column(name)?;
        match &column.kind {
            BatchColumnKind::Jagged { bytes, offsets }
                if column.type_name == T::root_type_name() =>
            {
                Ok(JaggedColumn::new(bytes, offsets))
            }
            _ => Err(self.schema_mismatch(column, T::expected_type())),
        }
    }

    /// Returns a borrowed string-column view for a selected string branch.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.read::<froot::Tree>("Events")?;
    /// let mut batches = tree.select(["label"])?.batches(1024)?;
    /// let batch = batches.next().unwrap()?;
    ///
    /// let labels = batch.column_str("label")?;
    /// let first = labels.get(0).unwrap();
    /// # let _ = first;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn column_str(&self, name: &str) -> Result<StringColumn<'_>> {
        let column = self.find_column(name)?;
        match &column.kind {
            BatchColumnKind::String { bytes, offsets } => Ok(StringColumn::new(bytes, offsets)),
            _ => Err(self.schema_mismatch(column, ExpectedType::Rust("String"))),
        }
    }

    fn find_column(&self, name: &str) -> Result<&BatchColumn> {
        self.columns
            .iter()
            .find(|column| column.name == name)
            .ok_or_else(|| Error::MissingPath {
                path: name.to_owned(),
                context: Box::new(self.context.clone()),
            })
    }

    fn schema_mismatch(&self, column: &BatchColumn, expected: ExpectedType) -> Error {
        Error::SchemaMismatch {
            expected,
            found: column.found_type(),
            context: Box::new(column.context.clone()),
        }
    }
}

#[derive(Debug)]
pub(crate) struct BatchColumn {
    name: String,
    type_name: String,
    context: ErrorContext,
    kind: BatchColumnKind,
}

impl BatchColumn {
    pub(crate) fn flat(
        name: String,
        type_name: String,
        context: ErrorContext,
        len: usize,
        bytes: Vec<u8>,
    ) -> Self {
        Self {
            name,
            type_name,
            context,
            kind: BatchColumnKind::Flat { len, bytes },
        }
    }

    pub(crate) fn jagged(
        name: String,
        type_name: String,
        context: ErrorContext,
        bytes: Vec<u8>,
        offsets: Vec<usize>,
    ) -> Self {
        Self {
            name,
            type_name,
            context,
            kind: BatchColumnKind::Jagged { bytes, offsets },
        }
    }

    pub(crate) fn string(
        name: String,
        context: ErrorContext,
        bytes: Vec<u8>,
        offsets: Vec<usize>,
    ) -> Self {
        Self {
            name,
            type_name: "Char_t".to_owned(),
            context,
            kind: BatchColumnKind::String { bytes, offsets },
        }
    }

    fn found_type(&self) -> FoundType {
        match &self.kind {
            BatchColumnKind::Flat { len: 1, .. } => FoundType::Primitive(self.type_name.to_owned()),
            BatchColumnKind::Flat { len, .. } => {
                FoundType::Primitive(format!("{}[{len}]", self.type_name))
            }
            BatchColumnKind::Jagged { .. } => FoundType::Primitive(format!("{}[]", self.type_name)),
            BatchColumnKind::String { .. } => FoundType::Description("ROOT string".to_owned()),
        }
    }
}

#[derive(Debug)]
pub(crate) enum BatchColumnKind {
    Flat { len: usize, bytes: Vec<u8> },
    Jagged { bytes: Vec<u8>, offsets: Vec<usize> },
    String { bytes: Vec<u8>, offsets: Vec<usize> },
}

/// Borrowed typed view over a flat batch column.
#[derive(Debug)]
pub struct Column<'a, T> {
    bytes: &'a [u8],
    row_count: usize,
    marker: PhantomData<T>,
}

impl<'a, T> Column<'a, T>
where
    T: BranchItem,
{
    fn new(bytes: &'a [u8], row_count: usize) -> Self {
        Self {
            bytes,
            row_count,
            marker: PhantomData,
        }
    }

    /// Returns the number of entries in the column view.
    #[must_use]
    pub fn len(&self) -> usize {
        self.row_count
    }

    /// Returns `true` when the column view contains no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.row_count == 0
    }

    /// Returns the typed value at a given row index.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<T> {
        let width = self.item_width();
        let start = index.checked_mul(width)?;
        let end = start.checked_add(width)?;
        self.bytes
            .get(start..end)
            .and_then(|bytes| T::decode(bytes).ok())
    }

    /// Returns an iterator over the typed values in the column view.
    pub fn iter(&self) -> impl Iterator<Item = T> + '_ {
        let width = self.item_width();
        self.bytes
            .chunks_exact(width)
            .map(|bytes| T::decode(bytes).expect("validated batch column item should decode"))
    }

    fn item_width(&self) -> usize {
        self.bytes.len() / self.row_count.max(1)
    }
}

/// Borrowed typed view over a jagged batch column.
#[derive(Debug)]
pub struct JaggedColumn<'a, T> {
    bytes: &'a [u8],
    offsets: &'a [usize],
    marker: PhantomData<T>,
}

impl<'a, T> JaggedColumn<'a, T>
where
    T: SliceItem,
{
    fn new(bytes: &'a [u8], offsets: &'a [usize]) -> Self {
        Self {
            bytes,
            offsets,
            marker: PhantomData,
        }
    }

    /// Returns the number of rows in the jagged column view.
    #[must_use]
    pub fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    /// Returns `true` when the column view contains no rows.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns a borrowed row view by row index.
    #[must_use]
    pub fn row(&self, index: usize) -> Option<JaggedRow<'a, T>> {
        let start = *self.offsets.get(index)?;
        let end = *self.offsets.get(index + 1)?;
        let bytes = self.bytes.get(start..end)?;
        Some(JaggedRow::new(bytes))
    }

    /// Returns an iterator over the borrowed row views.
    pub fn iter(&self) -> impl Iterator<Item = JaggedRow<'a, T>> + '_ {
        (0..self.len()).filter_map(|index| self.row(index))
    }
}

/// Borrowed typed view over one row in a jagged batch column.
#[derive(Debug)]
pub struct JaggedRow<'a, T> {
    bytes: &'a [u8],
    marker: PhantomData<T>,
}

impl<'a, T> JaggedRow<'a, T>
where
    T: SliceItem,
{
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            marker: PhantomData,
        }
    }

    /// Returns the number of values in the row.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len() / T::byte_width()
    }

    /// Returns `true` when the row contains no values.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Returns the typed value at a given position within the row.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<T> {
        let width = T::byte_width();
        let start = index.checked_mul(width)?;
        let end = start.checked_add(width)?;
        self.bytes.get(start..end).map(T::decode)
    }

    /// Returns an iterator over the typed values in the row.
    pub fn iter(&self) -> impl Iterator<Item = T> + '_ {
        self.bytes.chunks_exact(T::byte_width()).map(T::decode)
    }
}

/// Borrowed string view over one selected batch column.
#[derive(Debug)]
pub struct StringColumn<'a> {
    bytes: &'a [u8],
    offsets: &'a [usize],
}

impl<'a> StringColumn<'a> {
    fn new(bytes: &'a [u8], offsets: &'a [usize]) -> Self {
        Self { bytes, offsets }
    }

    /// Returns the number of rows in the string column.
    #[must_use]
    pub fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    /// Returns `true` when the column contains no rows.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns a borrowed string by row index.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&'a str> {
        let start = *self.offsets.get(index)?;
        let end = *self.offsets.get(index + 1)?;
        let bytes = self.bytes.get(start..end)?;
        Some(std::str::from_utf8(bytes).expect("validated string batch should stay UTF-8"))
    }

    /// Returns an iterator over the borrowed strings in the column.
    pub fn iter(&self) -> impl Iterator<Item = &'a str> + '_ {
        (0..self.len()).filter_map(|index| self.get(index))
    }
}
