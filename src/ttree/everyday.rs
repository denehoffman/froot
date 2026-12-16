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
        // A TClonesArray carries its element class in the first entry.
        // Empty skims have no entry header and need no decoder to iterate.
        if self.entries() == 0 {
            self.file
                .check_cancelled("iterating an empty TTree", self.metadata.key_offset)?;
            return Ok(TreeBatches { reader: None });
        }
        let projection =
            self.prepare_projection_fields(self.schema().fields(), &DecoderRegistry::standard())?;
        self.selection(projection).batches()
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
    projection: PreparedProjection<'a, S>,
    entries: u64,
}

impl<'a, S: ByteSource> TreeSelection<'a, S> {
    /// The selected branch schema in caller order.
    pub fn schema(&self) -> &crate::Schema {
        self.projection.schema()
    }

    /// Scan selected branches together in original entry order.
    pub fn batches(&self) -> Result<TreeBatches<'a, S>, Error> {
        let target = BATCH_BYTES.max(self.projection.schema().row_bytes()?);
        let mut reader = self
            .projection
            .reader(0..self.entries, BATCH_ROWS, target)?;
        reader.reuse_spanning_baskets(BATCH_BYTES)?;
        Ok(TreeBatches {
            reader: Some(reader),
        })
    }

    /// Iterate over the selected branches' rows in original entry order.
    pub fn rows(&self) -> Result<Rows<TreeBatches<'a, S>>, Error> {
        Ok(Rows::new(self.batches()?))
    }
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

/// A fallible iterator over aligned TTree batches. It stops after the first error.
pub struct TreeBatches<'a, S> {
    reader: Option<ProjectionReader<'a, S>>,
}

impl<S: ByteSource> Iterator for TreeBatches<'_, S> {
    type Item = Result<TreeBatch, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.reader.as_mut()?.try_next_batch().transpose() {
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
