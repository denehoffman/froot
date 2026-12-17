use super::{PreparedProjection, ProjectionReader, TTree};
use crate::everyday::{BATCH_BYTES, BATCH_ROWS, named_field};
use crate::io::ByteSource;
use crate::resources::BudgetArray;
use crate::{
    Column, DecoderRegistry, Error, ErrorKind, EventBatch, FieldHandle, Rows, Scalar, ScalarBatch,
    ScalarValues, Shape,
};
use std::{iter::FusedIterator, marker::PhantomData, ops::Deref};

impl<'a, S: ByteSource> TTree<'a, S> {
    /// Read all branches one row at a time, in entry order.
    ///
    /// Use [`select`](Self::select) first to skip unused or unsupported branches.
    /// Each row keeps its batch alive.
    ///
    /// # Examples
    ///
    /// ```
    /// # fn main() -> Result<(), froot::Error> {
    /// # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_projection/events.root");
    /// let file = froot::open(path)?;
    /// let tree = file.tree("events")?;
    /// for row in tree.rows()? {
    ///     let row = row?;
    ///     println!("{}: {}", row.entry(), row.get::<f64>("y")?);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn rows(&self) -> Result<Rows<TreeBatches<'a, S>>, Error> {
        Ok(Rows::new(self.batches()?))
    }

    /// Read all branches in batches. Each branch covers the same entries within a batch.
    pub fn batches(&self) -> Result<TreeBatches<'a, S>, Error> {
        self.scan_all(self.entries())
    }

    /// Read all branches for just the accepted entries. See
    /// [`TreeSelection::batches_for`] for the ordering and I/O guarantees.
    pub fn batches_for<'e>(
        &self,
        entries: &'e [u64],
    ) -> Result<impl FusedIterator<Item = Result<SelectedTreeBatch, Error>> + use<'a, 'e, S>, Error>
    {
        check_entries(entries, self.entries())?;
        Ok(self.scan_all(entries.len() as u64)?.selected(entries))
    }

    /// Read complete rows after a cut on a smaller selection. These rows
    /// can be appended directly to a tree created from `self.schema()`.
    pub fn rows_for<'e>(
        &self,
        entries: &'e [u64],
    ) -> Result<impl FusedIterator<Item = Result<crate::ScanRow, Error>> + use<'a, 'e, S>, Error>
    {
        Ok(selected_rows(self.batches_for(entries)?))
    }

    fn scan_all(&self, count: u64) -> Result<TreeBatches<'a, S>, Error> {
        // Empty skims have no entry header to identify a TClonesArray.
        // Empty selections also need no decoder.
        if count == 0 {
            self.file
                .check_cancelled("iterating an empty TTree", self.metadata.key_offset)?;
            return Ok(TreeBatches { reader: None });
        }
        let projection =
            self.prepare_projection_fields(self.schema().fields(), &DecoderRegistry::standard())?;
        self.selection(projection).scan(count)
    }

    /// Select top-level branches by their literal stored names in caller order.
    pub fn select(
        &self,
        names: impl IntoIterator<IntoIter: ExactSizeIterator, Item: AsRef<[u8]>>,
    ) -> Result<TreeSelection<'a, S>, Error> {
        let names = names.into_iter();
        let mut fields = BudgetArray::<Option<FieldHandle>>::empty_slots(
            &self.file.memory_budget(),
            names.len(),
        )?;
        for (index, name) in names.enumerate() {
            let field = named_field(self.schema(), name.as_ref())?;
            let slots = fields.as_mut_slice();
            if index >= slots.len() {
                return Err(invalid_count());
            }
            if slots[..index]
                .iter()
                .flatten()
                .any(|prior| prior.same(&field))
            {
                return Err(self.projection_error(
                    ErrorKind::InvalidRequest,
                    "duplicate TTree projection field",
                ));
            }
            slots[index] = Some(field);
        }
        if fields.as_slice().last().is_some_and(Option::is_none) {
            return Err(invalid_count());
        }
        let fields = fields
            .as_mut_slice()
            .iter_mut()
            .map(|field| field.take().expect("checked selection length"));
        let projection = self.prepare_projection_fields(fields, &DecoderRegistry::standard())?;
        Ok(self.selection(projection))
    }

    /// Read one scalar branch as values or batches.
    ///
    /// `T` must match the stored type. Iterate directly for individual values
    /// or call `batches()` to borrow slices.
    pub fn branch<T: Scalar>(&self, name: impl AsRef<[u8]>) -> Result<TreeBranch<'a, S, T>, Error> {
        let field = named_field(self.schema(), name.as_ref())?;
        if field.shape() != Some(Shape::Primitive(T::TYPE)) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "stored branch does not match the requested scalar type",
            ));
        }
        let projection = self.prepare_projection(&[field])?;
        Ok(TreeBranch {
            selection: self.selection(projection),
            marker: PhantomData,
        })
    }

    fn selection(&self, projection: PreparedProjection<'a, S>) -> TreeSelection<'a, S> {
        TreeSelection {
            projection,
            entries: self.entries(),
        }
    }
}

fn invalid_count() -> Error {
    Error::codec(
        ErrorKind::InvalidRequest,
        "incorrect branch selection count",
    )
}

/// A prepared, ordered TTree projection with automatic batch sizing.
pub struct TreeSelection<'a, S> {
    pub(super) projection: PreparedProjection<'a, S>,
    entries: u64,
}

impl<'a, S: ByteSource> TreeSelection<'a, S> {
    /// The selected branch schema in caller order.
    pub fn schema(&self) -> &crate::Schema {
        self.projection.schema()
    }

    /// Scan selected branches together in original entry order.
    pub fn batches(&self) -> Result<TreeBatches<'a, S>, Error> {
        self.scan(self.entries)
    }

    fn scan(&self, count: u64) -> Result<TreeBatches<'a, S>, Error> {
        let target = BATCH_BYTES.max(self.projection.schema().row_bytes()?);
        let mut reader = self.projection.reader(0..count, BATCH_ROWS, target)?;
        reader.reuse_spanning_baskets(BATCH_BYTES)?;
        Ok(TreeBatches {
            reader: Some(reader),
        })
    }

    /// Decode only the given source entries, in strictly increasing order.
    ///
    /// A cut can be as simple as a scalar comparison or use several other
    /// branches. Each output batch retains its original entry numbers.
    /// An empty slice yields no batches. Duplicates, decreasing numbers and
    /// entries outside this tree are rejected before the scan starts.
    ///
    /// A basket containing a match is read and decompressed as a unit.
    /// Its other entries are skipped. Preparing a `TClonesArray` selection
    /// can also read the first basket to identify the stored element class.
    ///
    /// ```
    /// # fn main() -> Result<(), froot::Error> {
    /// # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_projection/events.root");
    /// let file = froot::open(path)?;
    /// let tree = file.tree("events")?;
    /// let mut keep = Vec::new();
    /// for row in tree.select(["x"])?.rows()? {
    ///     let row = row?;
    ///     if row.get::<i32>("x")? > 0 {
    ///         keep.push(row.entry());
    ///     }
    /// }
    /// for batch in tree.select(["y"])?.batches_for(&keep)? {
    ///     let batch = batch?;
    ///     for (&entry, &y) in batch.entries().iter().zip(batch.branch::<f64>("y")?) {
    ///         assert_eq!(y, entry as f64 + 0.25);
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn batches_for<'e>(
        &self,
        entries: &'e [u64],
    ) -> Result<impl FusedIterator<Item = Result<SelectedTreeBatch, Error>> + use<'a, 'e, S>, Error>
    {
        check_entries(entries, self.entries)?;
        Ok(self.scan(entries.len() as u64)?.selected(entries))
    }

    /// Iterate over the entries accepted by a previous cut. The row and
    /// its view report the original tree entry. See [`batches_for`](Self::batches_for)
    /// for the ordering and I/O guarantees.
    pub fn rows_for<'e>(
        &self,
        entries: &'e [u64],
    ) -> Result<impl FusedIterator<Item = Result<crate::ScanRow, Error>> + use<'a, 'e, S>, Error>
    {
        Ok(selected_rows(self.batches_for(entries)?))
    }

    /// Iterate over the selected branches' rows in original entry order.
    pub fn rows(&self) -> Result<Rows<TreeBatches<'a, S>>, Error> {
        Ok(Rows::new(self.batches()?))
    }
}

fn check_entries(entries: &[u64], total: u64) -> Result<(), Error> {
    if entries.last().is_some_and(|&last| last >= total)
        || entries.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return Err(Error::codec(
            ErrorKind::InvalidRequest,
            "expected strictly increasing entry numbers within the tree",
        ));
    }
    Ok(())
}

fn selected_rows(
    batches: impl FusedIterator<Item = Result<SelectedTreeBatch, Error>>,
) -> impl FusedIterator<Item = Result<crate::ScanRow, Error>> {
    Rows::new(batches.map(|batch| batch.map(|selected| selected.0)))
}

/// An owned, aligned batch of selected TTree branches.
pub struct TreeBatch(EventBatch);

impl TreeBatch {
    /// Borrow a selected scalar branch's values by its literal stored name.
    pub fn branch<T: Scalar>(&self, name: impl AsRef<[u8]>) -> Result<&[T], Error> {
        T::column(self.branch_column(name)?)
    }

    /// Inspect any selected branch, including arrays and records.
    pub fn branch_column(&self, name: impl AsRef<[u8]>) -> Result<Column<'_>, Error> {
        self.0.column(&named_field(self.0.schema(), name.as_ref())?)
    }
}

impl Deref for TreeBatch {
    type Target = EventBatch;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<TreeBatch> for EventBatch {
    fn from(batch: TreeBatch) -> Self {
        batch.0
    }
}

/// A compact batch of selected TTree entries. Entry numbers can have gaps,
/// so use [`entries`](Self::entries) to align the rows with the source tree.
pub struct SelectedTreeBatch(TreeBatch);

impl SelectedTreeBatch {
    /// Original entry numbers in the same order as the branch values.
    pub fn entries(&self) -> &[u64] {
        self.0.selected_entries().expect("selected projection")
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn schema(&self) -> &crate::Schema {
        self.0.schema()
    }

    /// Borrow the selected values of a scalar branch.
    pub fn branch<T: Scalar>(&self, name: impl AsRef<[u8]>) -> Result<&[T], Error> {
        self.0.branch(name)
    }

    /// Borrow a scalar, array or record branch by name.
    pub fn branch_column(&self, name: impl AsRef<[u8]>) -> Result<Column<'_>, Error> {
        self.0.branch_column(name)
    }

    /// Borrow a branch by its handle in this projection.
    pub fn column(&self, field: &FieldHandle) -> Result<Column<'_>, Error> {
        self.0.column(field)
    }

    /// Borrow a row by its position within this batch.
    pub fn row(&self, index: usize) -> Result<crate::EventRow<'_>, Error> {
        self.0.row(index)
    }
}

/// A fallible iterator over aligned TTree batches. It stops after the first error.
pub struct TreeBatches<'a, S> {
    reader: Option<ProjectionReader<'a, S>>,
}

impl<S: ByteSource> Iterator for TreeBatches<'_, S> {
    type Item = Result<TreeBatch, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_from(None)
    }
}

impl<'a, S: ByteSource> TreeBatches<'a, S> {
    fn selected(
        mut self,
        entries: &[u64],
    ) -> impl FusedIterator<Item = Result<SelectedTreeBatch, Error>> {
        std::iter::from_fn(move || {
            self.next_from(Some(entries))
                .map(|batch| batch.map(SelectedTreeBatch))
        })
        .fuse()
    }

    fn next_from(&mut self, selected: Option<&[u64]>) -> Option<Result<TreeBatch, Error>> {
        match self.reader.as_mut()?.try_next_from(selected).transpose() {
            Some(Ok(batch)) => Some(Ok(TreeBatch(batch))),
            terminal => {
                self.reader = None;
                terminal.map(|item| item.map(TreeBatch))
            }
        }
    }
}

impl<S: ByteSource> FusedIterator for TreeBatches<'_, S> {}

/// A checked single-branch scan. Iterate directly for values or call
/// [`batches`](Self::batches) for slices.
pub struct TreeBranch<'a, S, T> {
    selection: TreeSelection<'a, S>,
    marker: PhantomData<T>,
}

impl<'a, S: ByteSource, T: Scalar> TreeBranch<'a, S, T> {
    /// Scan the branch in original entry order with automatic batch sizing.
    pub fn batches(
        &self,
    ) -> Result<impl Iterator<Item = Result<ScalarBatch<T>, Error>> + use<'a, S, T>, Error> {
        Ok(self
            .selection
            .batches()?
            .map(|batch| ScalarBatch::new(batch?.into())))
    }
}

impl<'a, S: ByteSource, T: Scalar> IntoIterator for TreeBranch<'a, S, T> {
    type Item = Result<T, Error>;
    type IntoIter = ScalarValues<T, TreeBatches<'a, S>>;

    fn into_iter(self) -> Self::IntoIter {
        ScalarValues::new(self.selection.batches())
    }
}
