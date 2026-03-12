use std::any::Any;
use std::fmt;

#[cfg(feature = "rayon")]
use std::path::PathBuf;

#[cfg(feature = "rayon")]
use std::sync::Arc;

use crate::batch::{Batch, BatchColumn, BatchIter};
use crate::tree::{Branch, BranchCursor, BranchItem, PrimitiveKind, Tree};
#[cfg(feature = "rayon")]
use crate::tree::{BranchSnapshot, open_state};
use crate::{Error, ErrorContext, ExpectedType, FormatErrorKind, FoundType, Result};

/// Lazy projection iterator over a subset of supported tree branches.
///
/// A `Selection` yields owned [`Entry`] values. Each `Entry` contains the
/// branches requested when the selection was constructed, and values are only
/// read from the file as iteration advances.
///
/// This initial implementation supports flat primitive branches, top-level
/// `TLeafC` string branches, fixed-size primitive arrays, and top-level
/// count-based jagged primitive branches. Batches can be produced with
/// [`Selection::batches`], and path-backed files support parallel batches with
/// [`Selection::par_batches`] when the `rayon` cargo feature is enabled.
///
/// ```no_run
/// let file = froot::File::open("data.root")?;
/// let tree = file.tree("Events")?;
///
/// let rows = tree.select(["px", "py"])?;
/// for entry in rows.take(10) {
///     let entry = entry?;
///     let px: f32 = entry.get("px")?;
///     let py: f64 = entry.get("py")?;
///     # let _ = (px, py);
/// }
/// # Ok::<(), froot::Error>(())
/// ```
#[derive(Debug)]
pub struct Selection {
    tree_path: String,
    #[cfg(feature = "rayon")]
    source_path: Option<PathBuf>,
    entry_count: u64,
    next_entry: u64,
    columns: Vec<SelectionColumn>,
    failed: bool,
}

impl Selection {
    pub(crate) fn new<I, S>(tree: &Tree, names: I) -> Result<Self>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut columns = Vec::new();
        for name in names {
            let branch = tree.branch(name.as_ref())?.clone();
            columns.push(SelectionColumn::new(branch)?);
        }

        #[cfg(feature = "rayon")]
        let source_path = columns
            .first()
            .and_then(|column| column.context.file_path.clone())
            .or_else(|| {
                tree.branches()
                    .first()
                    .and_then(|branch| branch.error_context().file_path.clone())
            });

        Ok(Self {
            tree_path: tree.path().to_owned(),
            #[cfg(feature = "rayon")]
            source_path,
            entry_count: tree.entry_count(),
            next_entry: 0,
            columns,
            failed: false,
        })
    }

    fn fail(&mut self, error: Error) -> Error {
        self.failed = true;
        error
    }

    pub(crate) fn remaining_entries(&self) -> usize {
        let remaining = self.entry_count.saturating_sub(self.next_entry);
        usize::try_from(remaining).unwrap_or(usize::MAX)
    }

    pub(crate) fn advance_entries(&mut self, count: usize) -> Result<()> {
        if self.failed || count == 0 {
            return Ok(());
        }

        let remaining = self.remaining_entries();
        let advance = count.min(remaining);
        for column in &mut self.columns {
            if let Err(error) = column.advance_entries(advance) {
                return Err(self.fail(error));
            }
        }

        self.next_entry = self
            .next_entry
            .saturating_add(u64::try_from(advance).unwrap_or(u64::MAX));
        Ok(())
    }

    /// Groups the remaining selected entries into bounded-memory batches.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.tree("Events")?;
    /// let mut batches = tree.select(["px", "tracks_pt"])?.batches(1024)?;
    /// let batch = batches.next().unwrap()?;
    /// # let _ = batch;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn batches(self, entries_per_batch: usize) -> Result<BatchIter> {
        BatchIter::new(self, entries_per_batch)
    }

    /// Processes the remaining selected entries in parallel batches.
    ///
    /// This API is available with the `rayon` cargo feature and is only
    /// supported for files opened with [`crate::File::open`].
    #[cfg(feature = "rayon")]
    pub fn par_batches(
        self,
        entries_per_batch: usize,
    ) -> Result<impl rayon::prelude::ParallelIterator<Item = Result<Batch>>> {
        use rayon::prelude::*;

        let plan = Arc::new(ParallelSelectionPlan::new(self, entries_per_batch)?);
        let batch_count = plan.batch_count();
        Ok((0..batch_count)
            .into_par_iter()
            .map(move |batch_index| plan.read_batch(batch_index)))
    }

    pub(crate) fn next_batch(&mut self, entries_per_batch: usize) -> Result<Option<Batch>> {
        if self.failed || self.next_entry >= self.entry_count {
            return Ok(None);
        }

        let entry_start = self.next_entry;
        let batch_len = self.remaining_entries().min(entries_per_batch);
        let mut columns = Vec::with_capacity(self.columns.len());
        for column in &mut self.columns {
            match column.next_batch_column(entry_start, batch_len) {
                Ok(batch_column) => columns.push(batch_column),
                Err(error) => return Err(self.fail(error)),
            }
        }

        self.next_entry = self.next_entry.saturating_add(batch_len as u64);
        Ok(Some(Batch::new(
            entry_start,
            batch_len,
            self.batch_context(),
            columns,
        )))
    }

    fn entry_context(&self, entry_index: u64) -> ErrorContext {
        let mut context = self
            .columns
            .first()
            .map(|column| column.context.clone())
            .unwrap_or_default();
        context.object_path = Some(self.tree_path.clone());
        context.branch_path = None;
        context.class_name = None;
        context.class_version = None;
        context.offset = None;
        context.basket = None;
        context.entry = Some(entry_index);
        context
    }

    fn batch_context(&self) -> ErrorContext {
        let mut context = self.selection_context();
        context.entry = None;
        context
    }

    fn selection_context(&self) -> ErrorContext {
        let mut context = self
            .columns
            .first()
            .map(|column| column.context.clone())
            .unwrap_or_default();
        context.object_path = Some(self.tree_path.clone());
        context.branch_path = None;
        context.class_name = None;
        context.class_version = None;
        context.offset = None;
        context.basket = None;
        context.entry = None;
        context
    }
}

impl Iterator for Selection {
    type Item = Result<Entry>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed || self.next_entry >= self.entry_count {
            return None;
        }

        let entry_index = self.next_entry;
        let mut fields = Vec::with_capacity(self.columns.len());
        for column in &mut self.columns {
            match column.next_field(entry_index) {
                Ok(field) => fields.push(field),
                Err(error) => return Some(Err(self.fail(error))),
            }
        }

        self.next_entry = self.next_entry.saturating_add(1);
        Some(Ok(Entry {
            entry_index,
            context: self.entry_context(entry_index),
            fields,
        }))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.remaining_entries();
        (remaining, Some(remaining))
    }

    fn nth(&mut self, n: usize) -> Option<Self::Item> {
        if self.failed || self.next_entry >= self.entry_count {
            return None;
        }

        if let Err(error) = self.advance_entries(n) {
            return Some(Err(error));
        }

        self.next()
    }
}

/// Owned projected row returned by [`Selection`].
///
/// Entries only contain the branches named in the originating selection.
/// Flat values and strings are decoded on demand by [`Entry::get`].
/// Variable-length primitive branches can be accessed with
/// [`Entry::get_slice`].
#[derive(Debug)]
pub struct Entry {
    entry_index: u64,
    context: ErrorContext,
    fields: Vec<EntryField>,
}

impl Entry {
    /// Returns the zero-based entry index within the tree.
    #[must_use]
    pub fn entry_index(&self) -> u64 {
        self.entry_index
    }

    /// Decodes a selected branch value by name.
    ///
    /// Only branches included in the originating selection can be retrieved.
    /// Supported output types include numeric primitives, fixed-size arrays,
    /// and `String` for top-level `TLeafC` branches.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.tree("Events")?;
    /// let mut rows = tree.select(["px", "arr"])?;
    /// let first = rows.next().unwrap()?;
    ///
    /// let px: f32 = first.get("px")?;
    /// let arr: [i32; 2] = first.get("arr")?;
    /// # let _ = (px, arr);
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn get<T>(&self, name: &str) -> Result<T>
    where
        T: BranchItem,
    {
        let field = self.find_field(name)?;

        match &field.value {
            EntryFieldValue::Flat(bytes)
                if field.type_name == T::root_type_name()
                    && field.layout == FieldLayout::Flat(T::len()) =>
            {
                T::decode(bytes).map_err(|error| error.with_context(field.context.clone()))
            }
            EntryFieldValue::String(bytes)
                if field.layout == FieldLayout::String && T::is_string() =>
            {
                T::decode(bytes).map_err(|error| error.with_context(field.context.clone()))
            }
            _ => Err(self.schema_mismatch(field, T::expected_type())),
        }
    }

    /// Borrows a selected variable-length primitive branch by name.
    ///
    /// This accessor is intended for count-based jagged primitive branches
    /// selected through [`crate::Tree::select`].
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.tree("Events")?;
    /// let mut rows = tree.select(["tracks_pt"])?;
    /// let first = rows.next().unwrap()?;
    ///
    /// let tracks_pt: &[f32] = first.get_slice("tracks_pt")?;
    /// # let _ = tracks_pt;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn get_slice<T>(&self, name: &str) -> Result<&[T]>
    where
        T: SliceItem,
    {
        let field = self.find_field(name)?;

        match &field.value {
            EntryFieldValue::Jagged(values) if field.type_name == T::root_type_name() => values
                .as_slice::<T>()
                .ok_or_else(|| self.schema_mismatch(field, T::expected_type())),
            _ => Err(self.schema_mismatch(field, T::expected_type())),
        }
    }

    fn find_field(&self, name: &str) -> Result<&EntryField> {
        self.fields
            .iter()
            .find(|field| field.name == name)
            .ok_or_else(|| Error::MissingPath {
                path: name.to_owned(),
                context: Box::new(self.context.clone()),
            })
    }

    fn schema_mismatch(&self, field: &EntryField, expected: ExpectedType) -> Error {
        let mut context = field.context.clone();
        context.entry = Some(self.entry_index);
        Error::SchemaMismatch {
            expected,
            found: found_type(field.type_name, field.layout),
            context: Box::new(context),
        }
    }
}

#[derive(Debug)]
struct SelectionColumn {
    name: String,
    type_name: &'static str,
    layout: FieldLayout,
    primitive: Option<PrimitiveKind>,
    context: ErrorContext,
    #[cfg(feature = "rayon")]
    snapshot: BranchSnapshot,
    cursor: BranchCursor,
}

impl SelectionColumn {
    fn new(branch: Branch) -> Result<Self> {
        let type_name = branch.type_name();
        let layout = if branch.is_string() {
            FieldLayout::String
        } else if branch.is_jagged() {
            FieldLayout::Jagged
        } else {
            FieldLayout::Flat(branch.storage_len())
        };
        let primitive = branch.primitive_kind();
        let context = branch.error_context();
        #[cfg(feature = "rayon")]
        let snapshot = branch.snapshot();
        let cursor = branch.selection_cursor()?;

        Ok(Self {
            name: branch.name().to_owned(),
            type_name,
            layout,
            primitive,
            context,
            #[cfg(feature = "rayon")]
            snapshot,
            cursor,
        })
    }

    fn next_field(&mut self, entry_index: u64) -> Result<EntryField> {
        let value = match self.layout {
            FieldLayout::Flat(_) => EntryFieldValue::Flat(
                self.cursor
                    .next_flat_bytes()
                    .map_err(|error| self.cursor.fail(error))?,
            ),
            FieldLayout::Jagged => EntryFieldValue::Jagged(decode_jagged_values(
                self.primitive.expect("jagged columns are always primitive"),
                self.cursor
                    .next_jagged_bytes()
                    .map_err(|error| self.cursor.fail(error))?,
            )),
            FieldLayout::String => EntryFieldValue::String(
                self.cursor
                    .next_string_bytes()
                    .map_err(|error| self.cursor.fail(error))?,
            ),
        };

        Ok(EntryField {
            name: self.name.clone(),
            type_name: self.type_name,
            layout: self.layout,
            context: {
                let mut context = self.context.clone();
                context.entry = Some(entry_index);
                context
            },
            value,
        })
    }

    fn advance_entries(&mut self, count: usize) -> Result<()> {
        self.cursor
            .advance_entries(count)
            .map_err(|error| self.cursor.fail(error))
    }

    fn next_batch_column(&mut self, entry_start: u64, entry_count: usize) -> Result<BatchColumn> {
        match self.layout {
            FieldLayout::Flat(len) => {
                let width = self.flat_item_width();
                let mut bytes = Vec::with_capacity(entry_count.saturating_mul(width));
                for _ in 0..entry_count {
                    bytes.extend(
                        self.cursor
                            .next_flat_bytes()
                            .map_err(|error| self.cursor.fail(error))?,
                    );
                }

                Ok(BatchColumn::flat(
                    self.name.clone(),
                    self.type_name,
                    self.context.clone(),
                    len,
                    bytes,
                ))
            }
            FieldLayout::Jagged => {
                let mut bytes = Vec::new();
                let mut offsets = Vec::with_capacity(entry_count.saturating_add(1));
                offsets.push(0);
                for _ in 0..entry_count {
                    let row = self
                        .cursor
                        .next_jagged_bytes()
                        .map_err(|error| self.cursor.fail(error))?;
                    bytes.extend(row);
                    offsets.push(bytes.len());
                }

                Ok(BatchColumn::jagged(
                    self.name.clone(),
                    self.type_name,
                    self.context.clone(),
                    bytes,
                    offsets,
                ))
            }
            FieldLayout::String => {
                let mut bytes = Vec::new();
                let mut offsets = Vec::with_capacity(entry_count.saturating_add(1));
                offsets.push(0);
                for index in 0..entry_count {
                    let row = self
                        .cursor
                        .next_string_bytes()
                        .map_err(|error| self.cursor.fail(error))?;
                    std::str::from_utf8(&row).map_err(|_| {
                        let mut context = self.context.clone();
                        context.entry = Some(entry_start.saturating_add(index as u64));
                        Error::format(FormatErrorKind::InvalidUtf8, context)
                    })?;
                    bytes.extend(row);
                    offsets.push(bytes.len());
                }

                Ok(BatchColumn::string(
                    self.name.clone(),
                    self.context.clone(),
                    bytes,
                    offsets,
                ))
            }
        }
    }

    fn flat_item_width(&self) -> usize {
        match self.layout {
            FieldLayout::Flat(len) => len.saturating_mul(
                self.primitive
                    .expect("flat numeric columns are always primitive")
                    .byte_width(),
            ),
            FieldLayout::Jagged | FieldLayout::String => 0,
        }
    }
}

#[derive(Debug)]
struct EntryField {
    name: String,
    type_name: &'static str,
    layout: FieldLayout,
    context: ErrorContext,
    value: EntryFieldValue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldLayout {
    Flat(usize),
    Jagged,
    String,
}

#[derive(Debug)]
enum EntryFieldValue {
    Flat(Vec<u8>),
    Jagged(JaggedValues),
    String(Vec<u8>),
}

fn decode_jagged_values(primitive: PrimitiveKind, bytes: Vec<u8>) -> JaggedValues {
    match primitive {
        PrimitiveKind::Int32 => JaggedValues::new(bytes.chunks_exact(4).map(decode_i32).collect()),
        PrimitiveKind::UInt32 => JaggedValues::new(bytes.chunks_exact(4).map(decode_u32).collect()),
        PrimitiveKind::Float32 => {
            JaggedValues::new(bytes.chunks_exact(4).map(decode_f32).collect())
        }
        PrimitiveKind::Float64 => {
            JaggedValues::new(bytes.chunks_exact(8).map(decode_f64).collect())
        }
    }
}

fn found_type(type_name: &'static str, layout: FieldLayout) -> FoundType {
    match layout {
        FieldLayout::Flat(1) => FoundType::Primitive(type_name.to_owned()),
        FieldLayout::Flat(len) => FoundType::Primitive(format!("{type_name}[{len}]")),
        FieldLayout::Jagged => FoundType::Primitive(format!("{type_name}[]")),
        FieldLayout::String => FoundType::Description("ROOT string".to_owned()),
    }
}

fn decode_i32(bytes: &[u8]) -> i32 {
    let mut array = [0_u8; 4];
    array.copy_from_slice(bytes);
    i32::from_be_bytes(array)
}

fn decode_u32(bytes: &[u8]) -> u32 {
    let mut array = [0_u8; 4];
    array.copy_from_slice(bytes);
    u32::from_be_bytes(array)
}

fn decode_f32(bytes: &[u8]) -> f32 {
    f32::from_bits(decode_u32(bytes))
}

fn decode_f64(bytes: &[u8]) -> f64 {
    let mut array = [0_u8; 8];
    array.copy_from_slice(bytes);
    f64::from_bits(u64::from_be_bytes(array))
}

struct JaggedValues(Box<dyn Any>);

impl JaggedValues {
    fn new<T>(values: Vec<T>) -> Self
    where
        T: 'static,
    {
        Self(Box::new(values))
    }

    fn as_slice<T>(&self) -> Option<&[T]>
    where
        T: 'static,
    {
        self.0.downcast_ref::<Vec<T>>().map(Vec::as_slice)
    }
}

impl fmt::Debug for JaggedValues {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JaggedValues(..)")
    }
}

/// Marker trait for primitive item types that can be borrowed as slices from
/// selected jagged branch values.
pub trait SliceItem: private::Sealed + Sized + 'static {
    #[doc(hidden)]
    fn root_type_name() -> &'static str;

    #[doc(hidden)]
    fn expected_type() -> ExpectedType;

    #[doc(hidden)]
    fn byte_width() -> usize;

    #[doc(hidden)]
    fn decode(bytes: &[u8]) -> Self;
}

macro_rules! impl_slice_item {
    ($ty:ty, $root_type:literal) => {
        impl private::Sealed for $ty {}

        impl SliceItem for $ty {
            fn root_type_name() -> &'static str {
                $root_type
            }

            fn expected_type() -> ExpectedType {
                ExpectedType::Rust(stringify!($ty))
            }

            fn byte_width() -> usize {
                std::mem::size_of::<$ty>()
            }

            fn decode(bytes: &[u8]) -> Self {
                decode_value::<$ty>(bytes)
            }
        }
    };
}

impl_slice_item!(i32, "Int_t");
impl_slice_item!(u32, "UInt_t");
impl_slice_item!(f32, "Float_t");
impl_slice_item!(f64, "Double_t");

fn decode_value<T>(bytes: &[u8]) -> T
where
    T: DecodeValue,
{
    T::decode(bytes)
}

trait DecodeValue: Sized {
    fn decode(bytes: &[u8]) -> Self;
}

impl DecodeValue for i32 {
    fn decode(bytes: &[u8]) -> Self {
        decode_i32(bytes)
    }
}

impl DecodeValue for u32 {
    fn decode(bytes: &[u8]) -> Self {
        decode_u32(bytes)
    }
}

impl DecodeValue for f32 {
    fn decode(bytes: &[u8]) -> Self {
        decode_f32(bytes)
    }
}

impl DecodeValue for f64 {
    fn decode(bytes: &[u8]) -> Self {
        decode_f64(bytes)
    }
}

#[cfg(feature = "rayon")]
#[derive(Debug)]
struct ParallelSelectionPlan {
    tree_path: String,
    file_path: PathBuf,
    next_entry: u64,
    remaining_entries: usize,
    entries_per_batch: usize,
    columns: Vec<ParallelColumnSpec>,
}

#[cfg(feature = "rayon")]
impl ParallelSelectionPlan {
    fn new(selection: Selection, entries_per_batch: usize) -> Result<Self> {
        if entries_per_batch == 0 {
            return Err(Error::format(
                crate::FormatErrorKind::InvalidLength {
                    field: "Selection::par_batches entries_per_batch",
                    value: 0,
                },
                ErrorContext::default(),
            ));
        }

        let remaining_entries = selection.remaining_entries();
        let file_path = selection
            .source_path
            .clone()
            .ok_or_else(|| Error::Unsupported {
                kind: crate::UnsupportedKind::Feature {
                    name: "parallel batches require File::open(path)",
                },
                context: Box::new(selection.selection_context()),
            })?;

        let columns = selection
            .columns
            .into_iter()
            .map(ParallelColumnSpec::from_column)
            .collect();

        Ok(Self {
            tree_path: selection.tree_path,
            file_path,
            next_entry: selection.next_entry,
            remaining_entries,
            entries_per_batch,
            columns,
        })
    }

    fn batch_count(&self) -> usize {
        if self.remaining_entries == 0 {
            0
        } else {
            self.remaining_entries
                .saturating_add(self.entries_per_batch - 1)
                / self.entries_per_batch
        }
    }

    fn read_batch(&self, batch_index: usize) -> Result<Batch> {
        let entry_start = self.next_entry.saturating_add(
            u64::try_from(batch_index.saturating_mul(self.entries_per_batch)).unwrap_or(u64::MAX),
        );
        let consumed = batch_index.saturating_mul(self.entries_per_batch);
        let batch_len = self
            .remaining_entries
            .saturating_sub(consumed)
            .min(self.entries_per_batch);

        let mut columns = Vec::with_capacity(self.columns.len());
        for column in &self.columns {
            let mut reopened = column.reopen_at(self.file_path.clone(), entry_start)?;
            columns.push(reopened.next_batch_column(entry_start, batch_len)?);
        }

        Ok(Batch::new(
            entry_start,
            batch_len,
            self.batch_context(),
            columns,
        ))
    }

    fn batch_context(&self) -> ErrorContext {
        let mut context = self
            .columns
            .first()
            .map(|column| column.context.clone())
            .unwrap_or_default();
        context.object_path = Some(self.tree_path.clone());
        context.branch_path = None;
        context.class_name = None;
        context.class_version = None;
        context.offset = None;
        context.basket = None;
        context.entry = None;
        context
    }
}

#[cfg(feature = "rayon")]
#[derive(Clone, Debug)]
struct ParallelColumnSpec {
    name: String,
    type_name: &'static str,
    layout: FieldLayout,
    primitive: Option<PrimitiveKind>,
    context: ErrorContext,
    snapshot: BranchSnapshot,
}

#[cfg(feature = "rayon")]
impl ParallelColumnSpec {
    fn from_column(column: SelectionColumn) -> Self {
        Self {
            name: column.name,
            type_name: column.type_name,
            layout: column.layout,
            primitive: column.primitive,
            context: column.context,
            snapshot: column.snapshot,
        }
    }

    fn reopen_at(&self, path: PathBuf, entry_start: u64) -> Result<SelectionColumn> {
        let state = open_state(path)?;
        Ok(SelectionColumn {
            name: self.name.clone(),
            type_name: self.type_name,
            layout: self.layout,
            primitive: self.primitive,
            context: self.context.clone(),
            snapshot: self.snapshot.clone(),
            cursor: BranchCursor::from_entry(self.snapshot.clone().into_branch(state), entry_start),
        })
    }
}

mod private {
    pub trait Sealed {}
}
