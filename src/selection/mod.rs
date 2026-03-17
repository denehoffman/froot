use crate::batch::{Batch, BatchColumn, BatchIter};
use crate::plan::{PlannedColumnSpec, SelectionPlan};
use crate::tree::{
    Branch, BranchCursor, PrimitiveKind, SplitFieldSpec, SplitObjectSpec, Tree, open_state,
};
use crate::{Error, ErrorContext, FormatErrorKind, Result};
use std::path::PathBuf;

mod entry;

pub(crate) use self::entry::FieldLayout;
pub use self::entry::{Entry, SliceItem};
use self::entry::{EntryField, EntryFieldValue, build_split_object, decode_jagged_values};

/// Lazy projection iterator over a subset of supported tree branches.
///
/// A `Selection` yields owned [`Entry`] values. Each `Entry` contains the
/// branches requested when the selection was constructed, and values are only
/// read from the file as iteration advances.
///
/// This initial implementation supports flat primitive branches, supported
/// ROOT string branches, fixed-size primitive arrays, and top-level
/// count-based jagged primitive branches. Batches can be produced with
/// [`Selection::batches`], and path-backed files support parallel batches with
/// [`Selection::par_batches`] when the `rayon` cargo feature is enabled.
///
/// ```no_run
/// let file = froot::File::open("data.root")?;
/// let tree = file.read::<froot::Tree>("Events")?;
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
    source_path: Option<PathBuf>,
    entry_count: u64,
    next_entry: u64,
    columns: Vec<SelectionColumn>,
    objects: Vec<SelectionObject>,
    failed: bool,
}

impl Selection {
    pub(crate) fn new<I, S>(tree: &Tree, names: I) -> Result<Self>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut columns = Vec::new();
        let mut objects = Vec::new();
        for name in names {
            let name = name.as_ref();
            match tree.branch(name) {
                Ok(branch) if branch.is_split_object() => {
                    let spec = tree.split_object(name)?;
                    for branch_name in split_object_leaf_branches(spec) {
                        let branch = tree.branch(branch_name)?.clone();
                        push_selection_column(&mut columns, branch)?;
                    }
                    objects.push(SelectionObject::new(name.to_owned(), spec.clone()));
                }
                Ok(branch) => push_selection_column(&mut columns, branch.clone())?,
                Err(Error::MissingPath { .. }) => {
                    let spec = tree.split_object(name)?;
                    for branch_name in split_object_leaf_branches(spec) {
                        let branch = tree.branch(branch_name)?.clone();
                        push_selection_column(&mut columns, branch)?;
                    }
                    objects.push(SelectionObject::new(name.to_owned(), spec.clone()));
                }
                Err(error @ Error::AmbiguousPath { .. }) => return Err(error),
                Err(error) => return Err(error),
            }
        }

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
            source_path,
            entry_count: tree.entry_count(),
            next_entry: 0,
            columns,
            objects,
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

    fn size_hint_remaining(&self) -> (usize, Option<usize>) {
        if self.failed {
            return (0, Some(0));
        }

        let remaining = self.remaining_entries();
        if remaining == 0 {
            (0, Some(0))
        } else {
            (1, Some(remaining))
        }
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
    /// This sequential batch API is supported for both [`crate::File::open`]
    /// and [`crate::File::from_reader`].
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.read::<froot::Tree>("Events")?;
    /// let mut batches = tree.select(["px", "tracks_pt"])?.batches(1024)?;
    /// let batch = batches.next().unwrap()?;
    /// # let _ = batch;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn batches(self, entries_per_batch: usize) -> Result<BatchIter> {
        BatchIter::new(self, entries_per_batch)
    }

    /// Plans the remaining selected entries into deferred bounded batches.
    ///
    /// This API is intended for user-managed scheduling. Planned batches do
    /// not read any entry data until [`crate::PlannedBatch::read`] is called.
    /// Planning is supported for files opened with [`crate::File::open`].
    /// Reader-backed files opened with [`crate::File::from_reader`] return a
    /// structured unsupported error because planned batches may need to reopen
    /// the file later by path.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.read::<froot::Tree>("Events")?;
    /// let plan = tree.select(["px", "tracks_pt"])?.plan_batches(1024)?;
    /// let first = plan.batch(0).unwrap();
    /// let batch = first.read()?;
    /// # let _ = batch;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn plan_batches(self, entries_per_batch: usize) -> Result<SelectionPlan> {
        if entries_per_batch == 0 {
            return Err(Error::format(
                FormatErrorKind::InvalidLength {
                    field: "Selection::plan_batches entries_per_batch",
                    value: 0,
                },
                ErrorContext::default(),
            ));
        }

        self.into_plan(
            entries_per_batch,
            "planned batches require File::open(path)",
        )
    }

    /// Processes the remaining selected entries in parallel batches.
    ///
    /// This API is available with the `rayon` cargo feature and is only
    /// supported for files opened with [`crate::File::open`]. Reader-backed
    /// files opened with [`crate::File::from_reader`] return a structured
    /// unsupported error because parallel workers need to reopen the file by
    /// path.
    #[cfg(feature = "rayon")]
    pub fn par_batches(
        self,
        entries_per_batch: usize,
    ) -> Result<impl rayon::prelude::ParallelIterator<Item = Result<Batch>>> {
        use rayon::prelude::*;

        if entries_per_batch == 0 {
            return Err(Error::format(
                crate::FormatErrorKind::InvalidLength {
                    field: "Selection::par_batches entries_per_batch",
                    value: 0,
                },
                ErrorContext::default(),
            ));
        }

        let plan = self.into_plan(
            entries_per_batch,
            "parallel batches require File::open(path)",
        )?;
        let batch_count = plan.batch_count();
        Ok((0..batch_count).into_par_iter().map(move |batch_index| {
            plan.batch(batch_index)
                .expect("batch index should stay within the planned range")
                .read()
        }))
    }

    pub(crate) fn next_batch(&mut self, entries_per_batch: usize) -> Result<Option<Batch>> {
        if !self.objects.is_empty() {
            return Err(self.fail(Error::Unsupported {
                kind: crate::UnsupportedKind::Feature {
                    name: "batching reconstructed split ROOT objects",
                },
                context: Box::new(self.batch_context()),
            }));
        }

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

    fn into_plan(
        self,
        entries_per_batch: usize,
        missing_path_feature_name: &'static str,
    ) -> Result<SelectionPlan> {
        if !self.objects.is_empty() {
            return Err(Error::Unsupported {
                kind: crate::UnsupportedKind::Feature {
                    name: "planned batches for reconstructed split ROOT objects",
                },
                context: Box::new(self.selection_context()),
            });
        }

        let remaining_entries = if self.failed {
            0
        } else {
            self.remaining_entries()
        };
        let file_path = self.source_path.clone().ok_or_else(|| Error::Unsupported {
            kind: crate::UnsupportedKind::Feature {
                name: missing_path_feature_name,
            },
            context: Box::new(self.selection_context()),
        })?;
        let columns = self
            .columns
            .into_iter()
            .map(SelectionColumn::into_planned_spec)
            .collect();

        Ok(SelectionPlan::new(
            self.tree_path,
            file_path,
            self.next_entry,
            remaining_entries,
            entries_per_batch,
            columns,
        ))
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

        for object in &self.objects {
            match object.to_entry_field(&fields, self.entry_context(entry_index)) {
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
        self.size_hint_remaining()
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

fn push_selection_column(columns: &mut Vec<SelectionColumn>, branch: Branch) -> Result<()> {
    if columns.iter().any(|column| column.name == branch.name()) {
        return Ok(());
    }
    columns.push(SelectionColumn::new(branch)?);
    Ok(())
}

fn split_object_leaf_branches(spec: &SplitObjectSpec) -> Vec<&str> {
    let mut names = Vec::new();
    for field in spec.fields() {
        match field {
            SplitFieldSpec::Leaf { branch_name, .. } => names.push(branch_name.as_str()),
            SplitFieldSpec::ObjectArray { object, .. } | SplitFieldSpec::Object { object, .. } => {
                names.extend(split_object_leaf_branches(object))
            }
        }
    }
    names
}

#[derive(Clone, Debug)]
struct SelectionObject {
    request_name: String,
    spec: SplitObjectSpec,
}

impl SelectionObject {
    fn new(request_name: String, spec: SplitObjectSpec) -> Self {
        Self { request_name, spec }
    }

    fn to_entry_field(
        &self,
        fields: &[EntryField],
        mut context: ErrorContext,
    ) -> Result<EntryField> {
        context.branch_path = Some(self.spec.name().to_owned());
        let object = build_split_object(&self.spec, fields, &context)?;
        Ok(EntryField {
            name: self.request_name.clone(),
            type_name: self.spec.class_name().to_owned(),
            layout: FieldLayout::Object,
            context,
            value: EntryFieldValue::Object(object),
        })
    }
}

#[derive(Debug)]
pub(crate) struct SelectionColumn {
    name: String,
    type_name: String,
    layout: FieldLayout,
    primitive: Option<PrimitiveKind>,
    context: ErrorContext,
    snapshot: crate::tree::BranchSnapshot,
    cursor: BranchCursor,
}

impl SelectionColumn {
    fn new(branch: Branch) -> Result<Self> {
        let type_name = branch.type_name();
        let layout = if branch.is_string() {
            FieldLayout::String
        } else if branch.is_stl_vector() {
            FieldLayout::Vector
        } else if branch.is_clones_array() {
            FieldLayout::ClonesArray
        } else if branch.is_object() {
            FieldLayout::Object
        } else if branch.is_jagged() {
            FieldLayout::Jagged
        } else {
            FieldLayout::Flat(branch.storage_len())
        };
        let primitive = branch.primitive_kind();
        let context = branch.error_context();
        let snapshot = branch.snapshot();
        let cursor = branch.selection_cursor()?;

        Ok(Self {
            name: branch.name().to_owned(),
            type_name: type_name.to_owned(),
            layout,
            primitive,
            context,
            snapshot,
            cursor,
        })
    }

    pub(crate) fn into_planned_spec(self) -> PlannedColumnSpec {
        PlannedColumnSpec::new(
            self.name,
            self.type_name,
            self.layout,
            self.primitive,
            self.context,
            self.snapshot,
        )
    }

    pub(crate) fn reopen_from_plan(
        spec: &PlannedColumnSpec,
        path: PathBuf,
        entry_start: u64,
    ) -> Result<Self> {
        let state = open_state(path).map_err(|error| error.with_context(spec.context().clone()))?;
        Ok(Self {
            name: spec.name().to_owned(),
            type_name: spec.type_name().to_owned(),
            layout: spec.layout(),
            primitive: spec.primitive(),
            context: spec.context().clone(),
            snapshot: spec.snapshot().clone(),
            cursor: BranchCursor::from_entry(
                spec.snapshot().clone().into_branch(state),
                entry_start,
            ),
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
            FieldLayout::Vector => EntryFieldValue::Vector(
                self.cursor
                    .next_stl_vector()
                    .map_err(|error| self.cursor.fail(error))?,
            ),
            FieldLayout::ClonesArray => EntryFieldValue::ClonesArray(
                self.cursor
                    .next_clones()
                    .map_err(|error| self.cursor.fail(error))?,
            ),
            FieldLayout::Object => EntryFieldValue::Object(
                self.cursor
                    .next_object()
                    .map_err(|error| self.cursor.fail(error))?,
            ),
        };

        Ok(EntryField {
            name: self.name.clone(),
            type_name: self.type_name.clone(),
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

    pub(crate) fn next_batch_column(
        &mut self,
        entry_start: u64,
        entry_count: usize,
    ) -> Result<BatchColumn> {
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
                    self.type_name.clone(),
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
                    self.type_name.clone(),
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
            FieldLayout::ClonesArray | FieldLayout::Object | FieldLayout::Vector => {
                Err(Error::Unsupported {
                    kind: crate::UnsupportedKind::Feature {
                        name: match self.layout {
                            FieldLayout::ClonesArray => "batching TClonesArray tree branches",
                            FieldLayout::Object => "batching ROOT object tree branches",
                            FieldLayout::Vector => "batching STL vector tree branches",
                            FieldLayout::Flat(_) | FieldLayout::Jagged | FieldLayout::String => {
                                unreachable!("handled in earlier match arms")
                            }
                        },
                    },
                    context: Box::new({
                        let mut context = self.context.clone();
                        context.entry = Some(entry_start);
                        context
                    }),
                })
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
            FieldLayout::Jagged
            | FieldLayout::String
            | FieldLayout::Vector
            | FieldLayout::ClonesArray
            | FieldLayout::Object => 0,
        }
    }
}
