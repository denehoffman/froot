use crate::batch::{Batch, BatchColumn, BatchIter};
use crate::dynamic::{DynamicField, DynamicValue};
use crate::plan::{PlannedColumnSpec, SelectionPlan};
use crate::root_object::ClonesArrayObject;
use crate::tree::{
    Branch, BranchCursor, BranchItem, PrimitiveKind, SplitFieldSpec, SplitObjectSpec, Tree,
    open_state,
};
use crate::{DynamicObject, FromDynamicObject};
use crate::{Error, ErrorContext, ExpectedType, FormatErrorKind, FoundType, Result};
use std::any::Any;
use std::fmt;
use std::path::PathBuf;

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
    /// let tree = file.tree("Events")?;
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
    /// let tree = file.tree("Events")?;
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

/// Owned projected row returned by [`Selection`].
///
/// Entries only contain the branches named in the originating selection.
/// Flat values and strings are decoded on demand by [`Entry::get`].
/// Variable-length primitive branches can be accessed with
/// [`Entry::get_slice`], object branches with [`Entry::get_object`], and
/// `TClonesArray` object branches with [`Entry::get_clones`]. STL vector
/// branches can be accessed with [`Entry::get_vec`].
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
    /// and `String` for supported ROOT string branches.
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
            _ => Err(self.get_mismatch(field, T::expected_type())),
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
            _ => Err(self.get_slice_mismatch(field, T::expected_type())),
        }
    }

    /// Decodes a selected STL vector branch into a `Vec` by name.
    ///
    /// This accessor is intended for supported ROOT `std::vector<T>` tree
    /// branches selected through [`crate::Tree::select`].
    pub fn get_vec<T>(&self, name: &str) -> Result<Vec<T>>
    where
        T: crate::dynamic::DynamicFieldValue,
    {
        let field = self.find_field(name)?;

        match &field.value {
            EntryFieldValue::Vector(values) if field.layout == FieldLayout::Vector => values
                .iter()
                .map(|value| {
                    T::decode(value).ok_or_else(|| {
                        self.schema_mismatch(
                            field,
                            ExpectedType::Description(format!("Vec<{}>", T::expected_type())),
                        )
                    })
                })
                .collect(),
            _ => Err(self.get_vec_mismatch(
                field,
                ExpectedType::Description(format!("Vec<{}>", T::expected_type())),
            )),
        }
    }

    /// Returns a selected `TClonesArray` object branch by name.
    pub fn get_clones(&self, name: &str) -> Result<&ClonesArrayObject> {
        let field = self.find_field(name)?;

        match &field.value {
            EntryFieldValue::ClonesArray(object) if field.layout == FieldLayout::ClonesArray => {
                Ok(object)
            }
            _ => Err(self.get_clones_mismatch(field)),
        }
    }

    /// Returns typed values from a selected `TClonesArray` object branch.
    ///
    /// ```no_run
    /// struct Hit {
    ///     count: i32,
    /// }
    ///
    /// impl froot::FromDynamicObject for Hit {
    ///     fn from_dynamic_object(object: &froot::DynamicObject) -> froot::Result<Self> {
    ///         Ok(Self {
    ///             count: object.get("count")?,
    ///         })
    ///     }
    /// }
    ///
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.tree("Events")?;
    /// let entry = tree.select(["hits"])?.next().transpose()?.unwrap();
    /// let hits = entry.cast_clones::<Hit>("hits")?;
    /// # let _ = hits;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn cast_clones<T>(&self, name: &str) -> Result<Vec<T>>
    where
        T: FromDynamicObject,
    {
        self.get_clones(name)?.cast_items::<T>()
    }

    /// Returns a selected supported object branch by name.
    pub fn get_object(&self, name: &str) -> Result<&DynamicObject> {
        let field = self.find_field(name)?;

        match &field.value {
            EntryFieldValue::Object(object) if field.layout == FieldLayout::Object => Ok(object),
            _ => Err(self.get_object_mismatch(field)),
        }
    }

    /// Returns a typed value from a selected supported object branch.
    ///
    /// ```no_run
    /// struct Particle {
    ///     pt: f64,
    /// }
    ///
    /// impl froot::FromDynamicObject for Particle {
    ///     fn from_dynamic_object(object: &froot::DynamicObject) -> froot::Result<Self> {
    ///         Ok(Self {
    ///             pt: object.get("pt")?,
    ///         })
    ///     }
    /// }
    ///
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.tree("Events")?;
    /// let entry = tree.select(["FinalState"])?.next().transpose()?.unwrap();
    /// let particle = entry.cast_object::<Particle>("FinalState")?;
    /// # let _ = particle;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn cast_object<T>(&self, name: &str) -> Result<T>
    where
        T: FromDynamicObject,
    {
        self.get_object(name)?.cast::<T>()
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
            found: found_type(&field.type_name, field.layout),
            context: Box::new(context),
        }
    }

    fn get_mismatch(&self, field: &EntryField, expected: ExpectedType) -> Error {
        match field.layout {
            FieldLayout::Jagged => self.schema_mismatch(
                field,
                ExpectedType::Description("slice via Entry::get_slice(...)".to_owned()),
            ),
            FieldLayout::Vector => self.schema_mismatch(
                field,
                ExpectedType::Description("Vec via Entry::get_vec(...)".to_owned()),
            ),
            FieldLayout::ClonesArray => self.schema_mismatch(
                field,
                ExpectedType::Description("TClonesArray via Entry::get_clones(...)".to_owned()),
            ),
            FieldLayout::Object => self.schema_mismatch(
                field,
                ExpectedType::Description("ROOT object via Entry::get_object(...)".to_owned()),
            ),
            _ => self.schema_mismatch(field, expected),
        }
    }

    fn get_slice_mismatch(&self, field: &EntryField, expected: ExpectedType) -> Error {
        match field.layout {
            FieldLayout::Flat(_) | FieldLayout::String => self.schema_mismatch(
                field,
                ExpectedType::Description("scalar value via Entry::get(...)".to_owned()),
            ),
            FieldLayout::Vector => self.schema_mismatch(
                field,
                ExpectedType::Description("Vec via Entry::get_vec(...)".to_owned()),
            ),
            FieldLayout::ClonesArray => self.schema_mismatch(
                field,
                ExpectedType::Description("TClonesArray via Entry::get_clones(...)".to_owned()),
            ),
            FieldLayout::Object => self.schema_mismatch(
                field,
                ExpectedType::Description("ROOT object via Entry::get_object(...)".to_owned()),
            ),
            FieldLayout::Jagged => self.schema_mismatch(field, expected),
        }
    }

    fn get_vec_mismatch(&self, field: &EntryField, expected: ExpectedType) -> Error {
        match field.layout {
            FieldLayout::Flat(_) | FieldLayout::String => self.schema_mismatch(
                field,
                ExpectedType::Description("scalar value via Entry::get(...)".to_owned()),
            ),
            FieldLayout::Jagged => self.schema_mismatch(
                field,
                ExpectedType::Description("slice via Entry::get_slice(...)".to_owned()),
            ),
            FieldLayout::ClonesArray => self.schema_mismatch(
                field,
                ExpectedType::Description("TClonesArray via Entry::get_clones(...)".to_owned()),
            ),
            FieldLayout::Object => self.schema_mismatch(
                field,
                ExpectedType::Description("ROOT object via Entry::get_object(...)".to_owned()),
            ),
            FieldLayout::Vector => self.schema_mismatch(field, expected),
        }
    }

    fn get_object_mismatch(&self, field: &EntryField) -> Error {
        match field.layout {
            FieldLayout::ClonesArray => self.schema_mismatch(
                field,
                ExpectedType::Description("TClonesArray via Entry::get_clones(...)".to_owned()),
            ),
            FieldLayout::Vector => self.schema_mismatch(
                field,
                ExpectedType::Description("Vec via Entry::get_vec(...)".to_owned()),
            ),
            FieldLayout::Jagged => self.schema_mismatch(
                field,
                ExpectedType::Description("slice via Entry::get_slice(...)".to_owned()),
            ),
            FieldLayout::Flat(_) | FieldLayout::String => self.schema_mismatch(
                field,
                ExpectedType::Description("scalar value via Entry::get(...)".to_owned()),
            ),
            FieldLayout::Object => {
                self.schema_mismatch(field, ExpectedType::Description("ROOT object".to_owned()))
            }
        }
    }

    fn get_clones_mismatch(&self, field: &EntryField) -> Error {
        match field.layout {
            FieldLayout::Object => self.schema_mismatch(
                field,
                ExpectedType::Description("ROOT object via Entry::get_object(...)".to_owned()),
            ),
            FieldLayout::Vector => self.schema_mismatch(
                field,
                ExpectedType::Description("Vec via Entry::get_vec(...)".to_owned()),
            ),
            FieldLayout::Jagged => self.schema_mismatch(
                field,
                ExpectedType::Description("slice via Entry::get_slice(...)".to_owned()),
            ),
            FieldLayout::Flat(_) | FieldLayout::String => self.schema_mismatch(
                field,
                ExpectedType::Description("scalar value via Entry::get(...)".to_owned()),
            ),
            FieldLayout::ClonesArray => {
                self.schema_mismatch(field, ExpectedType::Description("TClonesArray".to_owned()))
            }
        }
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

#[derive(Debug)]
struct EntryField {
    name: String,
    type_name: String,
    layout: FieldLayout,
    context: ErrorContext,
    value: EntryFieldValue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldLayout {
    Flat(usize),
    Jagged,
    String,
    Vector,
    ClonesArray,
    Object,
}

#[derive(Debug)]
enum EntryFieldValue {
    Flat(Vec<u8>),
    Jagged(JaggedValues),
    String(Vec<u8>),
    Vector(Vec<DynamicValue>),
    ClonesArray(ClonesArrayObject),
    Object(DynamicObject),
}

fn decode_jagged_values(primitive: PrimitiveKind, bytes: Vec<u8>) -> JaggedValues {
    match primitive {
        PrimitiveKind::Int8 => {
            JaggedValues::new(bytes.into_iter().map(|value| value as i8).collect())
        }
        PrimitiveKind::UInt8 => JaggedValues::new(bytes),
        PrimitiveKind::Int16 => JaggedValues::new(bytes.chunks_exact(2).map(decode_i16).collect()),
        PrimitiveKind::UInt16 => JaggedValues::new(bytes.chunks_exact(2).map(decode_u16).collect()),
        PrimitiveKind::Int32 => JaggedValues::new(bytes.chunks_exact(4).map(decode_i32).collect()),
        PrimitiveKind::UInt32 => JaggedValues::new(bytes.chunks_exact(4).map(decode_u32).collect()),
        PrimitiveKind::Int64 => JaggedValues::new(bytes.chunks_exact(8).map(decode_i64).collect()),
        PrimitiveKind::UInt64 => JaggedValues::new(bytes.chunks_exact(8).map(decode_u64).collect()),
        PrimitiveKind::Bool => {
            JaggedValues::new(bytes.into_iter().map(|value| value != 0).collect())
        }
        PrimitiveKind::Float32 => {
            JaggedValues::new(bytes.chunks_exact(4).map(decode_f32).collect())
        }
        PrimitiveKind::Float64 => {
            JaggedValues::new(bytes.chunks_exact(8).map(decode_f64).collect())
        }
    }
}

fn found_type(type_name: &str, layout: FieldLayout) -> FoundType {
    match layout {
        FieldLayout::Flat(1) => FoundType::Primitive(type_name.to_owned()),
        FieldLayout::Flat(len) => FoundType::Primitive(format!("{type_name}[{len}]")),
        FieldLayout::Jagged => FoundType::Primitive(format!("{type_name}[]")),
        FieldLayout::String => FoundType::Description("ROOT string".to_owned()),
        FieldLayout::Vector => FoundType::Description(format!("{type_name} STL vector")),
        FieldLayout::ClonesArray => FoundType::Description("TClonesArray".to_owned()),
        FieldLayout::Object => FoundType::RootClass(type_name.to_owned()),
    }
}

fn build_split_object(
    spec: &SplitObjectSpec,
    fields: &[EntryField],
    context: &ErrorContext,
) -> Result<DynamicObject> {
    let mut dynamic_fields = Vec::with_capacity(spec.fields().len());
    for field in spec.fields() {
        match field {
            SplitFieldSpec::Leaf { name, branch_name } => {
                let entry_field = fields
                    .iter()
                    .find(|field| field.name == *branch_name)
                    .ok_or_else(|| Error::MissingPath {
                        path: branch_name.clone(),
                        context: Box::new(context.clone()),
                    })?;
                dynamic_fields.push(DynamicField::new(
                    name.clone(),
                    "",
                    entry_field_to_dynamic_value(entry_field)?,
                ));
            }
            SplitFieldSpec::ObjectArray { name, object } => {
                dynamic_fields.push(DynamicField::new(
                    name.clone(),
                    "",
                    DynamicValue::from(build_split_object_array(object, fields, context)?),
                ));
            }
            SplitFieldSpec::Object { name, object } => {
                dynamic_fields.push(DynamicField::new(
                    name.clone(),
                    "",
                    DynamicValue::from(build_split_object(object, fields, context)?),
                ));
            }
        }
    }

    Ok(DynamicObject::new(
        spec.class_name().to_owned(),
        spec.name().to_owned(),
        spec.title().to_owned(),
        dynamic_fields,
    ))
}

fn build_split_object_array(
    spec: &SplitObjectSpec,
    fields: &[EntryField],
    context: &ErrorContext,
) -> Result<Vec<DynamicValue>> {
    let columns = build_split_object_array_columns(spec, fields, context)?;
    let len = columns.first().map_or(0, SelectionSplitArrayColumn::len);
    if columns.iter().any(|column| column.len() != len) {
        return Err(Error::SchemaMismatch {
            expected: ExpectedType::Description(
                "matching split object-array field lengths".to_owned(),
            ),
            found: FoundType::Description("mismatched split object-array field lengths".to_owned()),
            context: Box::new(context.clone()),
        });
    }

    let mut items = Vec::with_capacity(len);
    for index in 0..len {
        let mut item_fields = Vec::with_capacity(columns.len());
        for column in &columns {
            item_fields.push(column.field_at(index));
        }
        items.push(DynamicValue::from(DynamicObject::new(
            spec.class_name().to_owned(),
            String::new(),
            String::new(),
            item_fields,
        )));
    }
    Ok(items)
}

fn build_split_object_array_columns(
    spec: &SplitObjectSpec,
    fields: &[EntryField],
    context: &ErrorContext,
) -> Result<Vec<SelectionSplitArrayColumn>> {
    let mut columns = Vec::with_capacity(spec.fields().len());
    for field in spec.fields() {
        match field {
            SplitFieldSpec::Leaf { name, branch_name } => {
                let entry_field = fields
                    .iter()
                    .find(|field| field.name == *branch_name)
                    .ok_or_else(|| Error::MissingPath {
                        path: branch_name.clone(),
                        context: Box::new(context.clone()),
                    })?;
                let DynamicValue::Array(values) = entry_field_to_dynamic_value(entry_field)? else {
                    return Err(Error::SchemaMismatch {
                        expected: ExpectedType::Description("split object-array leaf".to_owned()),
                        found: found_type(&entry_field.type_name, entry_field.layout),
                        context: Box::new(entry_field.context.clone()),
                    });
                };
                columns.push(SelectionSplitArrayColumn::Values {
                    name: name.clone(),
                    values,
                });
            }
            SplitFieldSpec::ObjectArray { name, object } => {
                let values = build_split_object_array(object, fields, context)?;
                columns.push(SelectionSplitArrayColumn::Values {
                    name: name.clone(),
                    values,
                });
            }
            SplitFieldSpec::Object { name, object } => {
                columns.push(SelectionSplitArrayColumn::Objects {
                    name: name.clone(),
                    class_name: object.class_name().to_owned(),
                    columns: build_split_object_array_columns(object, fields, context)?,
                });
            }
        }
    }
    Ok(columns)
}

enum SelectionSplitArrayColumn {
    Values {
        name: String,
        values: Vec<DynamicValue>,
    },
    Objects {
        name: String,
        class_name: String,
        columns: Vec<SelectionSplitArrayColumn>,
    },
}

impl SelectionSplitArrayColumn {
    fn len(&self) -> usize {
        match self {
            Self::Values { values, .. } => values.len(),
            Self::Objects { columns, .. } => columns.first().map_or(0, Self::len),
        }
    }

    fn field_at(&self, index: usize) -> DynamicField {
        match self {
            Self::Values { name, values } => {
                DynamicField::new(name.clone(), "", values[index].clone())
            }
            Self::Objects {
                name,
                class_name,
                columns,
            } => {
                let fields = columns
                    .iter()
                    .map(|column| column.field_at(index))
                    .collect();
                DynamicField::new(
                    name.clone(),
                    "",
                    DynamicValue::from(DynamicObject::new(
                        class_name.clone(),
                        String::new(),
                        String::new(),
                        fields,
                    )),
                )
            }
        }
    }
}

fn entry_field_to_dynamic_value(field: &EntryField) -> Result<DynamicValue> {
    match (&field.value, field.layout) {
        (EntryFieldValue::Flat(bytes), FieldLayout::Flat(1)) => {
            primitive_bytes_to_value(&field.type_name, bytes)
        }
        (EntryFieldValue::Flat(bytes), FieldLayout::Flat(len)) => {
            let width = primitive_byte_width(&field.type_name)?;
            let values = bytes
                .chunks_exact(width)
                .take(len)
                .map(|chunk| primitive_bytes_to_value(&field.type_name, chunk))
                .collect::<Result<Vec<_>>>()?;
            Ok(DynamicValue::from(values))
        }
        (EntryFieldValue::Jagged(values), FieldLayout::Jagged) => {
            jagged_values_to_dynamic(&field.type_name, values)
        }
        (EntryFieldValue::String(bytes), FieldLayout::String) => Ok(DynamicValue::from(
            String::from_utf8(bytes.clone())
                .map_err(|_| Error::format(FormatErrorKind::InvalidUtf8, field.context.clone()))?,
        )),
        (EntryFieldValue::Vector(values), FieldLayout::Vector) => {
            Ok(DynamicValue::stl_vector(values.clone()))
        }
        (EntryFieldValue::Object(object), FieldLayout::Object) => {
            Ok(DynamicValue::from(object.clone()))
        }
        _ => Err(Error::SchemaMismatch {
            expected: ExpectedType::Description("dynamic split object field".to_owned()),
            found: found_type(&field.type_name, field.layout),
            context: Box::new(field.context.clone()),
        }),
    }
}

fn primitive_byte_width(type_name: &str) -> Result<usize> {
    Ok(match type_name {
        "Char_t" | "UChar_t" | "Bool_t" => 1,
        "Short_t" | "UShort_t" => 2,
        "Int_t" | "UInt_t" | "Float_t" => 4,
        "Long64_t" | "ULong64_t" | "Double_t" => 8,
        other => {
            return Err(Error::Unsupported {
                kind: crate::UnsupportedKind::Feature {
                    name: "unsupported primitive split object field type",
                },
                context: Box::new(ErrorContext::default().with_class_name(other)),
            });
        }
    })
}

fn primitive_bytes_to_value(type_name: &str, bytes: &[u8]) -> Result<DynamicValue> {
    Ok(match type_name {
        "Char_t" => DynamicValue::from(decode_i8(bytes)),
        "UChar_t" => DynamicValue::from(decode_u8(bytes)),
        "Short_t" => DynamicValue::from(decode_i16(bytes)),
        "UShort_t" => DynamicValue::from(decode_u16(bytes)),
        "Int_t" => DynamicValue::from(decode_i32(bytes)),
        "UInt_t" => DynamicValue::from(decode_u32(bytes)),
        "Long64_t" => DynamicValue::from(decode_i64(bytes)),
        "ULong64_t" => DynamicValue::from(decode_u64(bytes)),
        "Bool_t" => DynamicValue::from(decode_bool(bytes)),
        "Float_t" => DynamicValue::from(decode_f32(bytes)),
        "Double_t" => DynamicValue::from(decode_f64(bytes)),
        other => {
            return Err(Error::Unsupported {
                kind: crate::UnsupportedKind::Feature {
                    name: "unsupported primitive split object field type",
                },
                context: Box::new(ErrorContext::default().with_class_name(other)),
            });
        }
    })
}

fn jagged_values_to_dynamic(type_name: &str, values: &JaggedValues) -> Result<DynamicValue> {
    let values = match type_name {
        "Char_t" => values
            .as_slice::<i8>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "UChar_t" => values
            .as_slice::<u8>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "Short_t" => values
            .as_slice::<i16>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "UShort_t" => values
            .as_slice::<u16>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "Int_t" => values
            .as_slice::<i32>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "UInt_t" => values
            .as_slice::<u32>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "Long64_t" => values
            .as_slice::<i64>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "ULong64_t" => values
            .as_slice::<u64>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "Bool_t" => values
            .as_slice::<bool>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "Float_t" => values
            .as_slice::<f32>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "Double_t" => values
            .as_slice::<f64>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        other => {
            return Err(Error::Unsupported {
                kind: crate::UnsupportedKind::Feature {
                    name: "unsupported jagged split object field type",
                },
                context: Box::new(ErrorContext::default().with_class_name(other)),
            });
        }
    };
    Ok(DynamicValue::from(values))
}

fn decode_i8(bytes: &[u8]) -> i8 {
    bytes[0] as i8
}

fn decode_u8(bytes: &[u8]) -> u8 {
    bytes[0]
}

fn decode_i16(bytes: &[u8]) -> i16 {
    let mut array = [0_u8; 2];
    array.copy_from_slice(bytes);
    i16::from_be_bytes(array)
}

fn decode_u16(bytes: &[u8]) -> u16 {
    let mut array = [0_u8; 2];
    array.copy_from_slice(bytes);
    u16::from_be_bytes(array)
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

fn decode_i64(bytes: &[u8]) -> i64 {
    let mut array = [0_u8; 8];
    array.copy_from_slice(bytes);
    i64::from_be_bytes(array)
}

fn decode_u64(bytes: &[u8]) -> u64 {
    let mut array = [0_u8; 8];
    array.copy_from_slice(bytes);
    u64::from_be_bytes(array)
}

fn decode_f64(bytes: &[u8]) -> f64 {
    let mut array = [0_u8; 8];
    array.copy_from_slice(bytes);
    f64::from_bits(u64::from_be_bytes(array))
}

fn decode_bool(bytes: &[u8]) -> bool {
    bytes[0] != 0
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

impl_slice_item!(i8, "Char_t");
impl_slice_item!(u8, "UChar_t");
impl_slice_item!(i16, "Short_t");
impl_slice_item!(u16, "UShort_t");
impl_slice_item!(i32, "Int_t");
impl_slice_item!(u32, "UInt_t");
impl_slice_item!(i64, "Long64_t");
impl_slice_item!(u64, "ULong64_t");
impl_slice_item!(bool, "Bool_t");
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

impl DecodeValue for i8 {
    fn decode(bytes: &[u8]) -> Self {
        decode_i8(bytes)
    }
}

impl DecodeValue for u8 {
    fn decode(bytes: &[u8]) -> Self {
        decode_u8(bytes)
    }
}

impl DecodeValue for i16 {
    fn decode(bytes: &[u8]) -> Self {
        decode_i16(bytes)
    }
}

impl DecodeValue for u16 {
    fn decode(bytes: &[u8]) -> Self {
        decode_u16(bytes)
    }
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

impl DecodeValue for i64 {
    fn decode(bytes: &[u8]) -> Self {
        decode_i64(bytes)
    }
}

impl DecodeValue for u64 {
    fn decode(bytes: &[u8]) -> Self {
        decode_u64(bytes)
    }
}

impl DecodeValue for f64 {
    fn decode(bytes: &[u8]) -> Self {
        decode_f64(bytes)
    }
}

impl DecodeValue for bool {
    fn decode(bytes: &[u8]) -> Self {
        decode_bool(bytes)
    }
}

mod private {
    pub trait Sealed {}
}
