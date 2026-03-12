use crate::tree::{Branch, BranchCursor, BranchItem, Tree};
use crate::{Error, ErrorContext, FoundType, Result};

/// Lazy projection iterator over a subset of flat tree branches.
///
/// A `Selection` yields owned [`Entry`] values. Each `Entry` contains the
/// branches requested when the selection was constructed, and values are only
/// read from the file as iteration advances.
///
/// This initial implementation supports flat primitive branches and fixed-size
/// primitive arrays. Count-based jagged branches, batching, and parallel
/// selection APIs will be added later.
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

        Ok(Self {
            tree_path: tree.path().to_owned(),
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

    fn remaining_entries(&self) -> usize {
        let remaining = self.entry_count.saturating_sub(self.next_entry);
        usize::try_from(remaining).unwrap_or(usize::MAX)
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
}

/// Owned projected row returned by [`Selection`].
///
/// Entries only contain the branches named in the originating selection.
/// Values are decoded on demand by [`Entry::get`].
#[derive(Clone, Debug)]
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
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.tree("Events")?;
    /// let mut rows = tree.select(["px", "arr"])?;
    /// let first = rows.next().transpose()?.unwrap();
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
        let field = self.fields.iter().find(|field| field.name == name).ok_or_else(|| {
            Error::MissingPath {
                path: name.to_owned(),
                context: Box::new(self.context.clone()),
            }
        })?;

        if field.type_name == T::root_type_name() && field.len == T::len() {
            return Ok(T::decode(&field.bytes));
        }

        let mut context = field.context.clone();
        context.entry = Some(self.entry_index);
        Err(Error::SchemaMismatch {
            expected: T::expected_type(),
            found: found_type(field.type_name, field.len),
            context: Box::new(context),
        })
    }
}

#[derive(Debug)]
struct SelectionColumn {
    name: String,
    type_name: &'static str,
    len: usize,
    context: ErrorContext,
    cursor: BranchCursor,
}

impl SelectionColumn {
    fn new(branch: Branch) -> Result<Self> {
        let type_name = branch.type_name();
        let len = branch.storage_len();
        let context = branch.error_context();
        let cursor = branch.selection_cursor()?;

        Ok(Self {
            name: branch.name().to_owned(),
            type_name,
            len,
            context,
            cursor,
        })
    }

    fn next_field(&mut self, entry_index: u64) -> Result<EntryField> {
        let bytes = self
            .cursor
            .next_flat_bytes()
            .map_err(|error| self.cursor.fail(error))?;

        Ok(EntryField {
            name: self.name.clone(),
            type_name: self.type_name,
            len: self.len,
            context: {
                let mut context = self.context.clone();
                context.entry = Some(entry_index);
                context
            },
            bytes,
        })
    }
}

#[derive(Clone, Debug)]
struct EntryField {
    name: String,
    type_name: &'static str,
    len: usize,
    context: ErrorContext,
    bytes: Vec<u8>,
}

fn found_type(type_name: &'static str, len: usize) -> FoundType {
    if len == 1 {
        FoundType::Primitive(type_name.to_owned())
    } else {
        FoundType::Primitive(format!("{type_name}[{len}]"))
    }
}
