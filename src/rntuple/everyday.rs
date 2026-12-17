use super::{
    RNTuple, RNTupleBatchReader, RNTuplePreparedRead,
    cache::{FieldCache, ScanCache},
    read::Progress,
};
use crate::batch::fit_batch;
use crate::everyday::{BATCH_BYTES, BATCH_ROWS, named_field};
use crate::io::ByteSource;
use crate::resources::BudgetArray;
use crate::schema::MemberSelection;
use crate::{
    Column, Error, ErrorKind, EventBatch, FieldHandle, ReadContext, Reservation, Rows, Scalar,
    ScalarBatch, ScalarValues, Schema, Shape,
};
use std::{iter::FusedIterator, marker::PhantomData, ops::Deref, rc::Rc};

impl<'a, S: ByteSource> RNTuple<'a, S> {
    /// Read all fields one row at a time, in entry order.
    ///
    /// Use [`select`](Self::select) first to skip unused or unsupported fields.
    /// Each row keeps its batch alive.
    ///
    /// ```
    /// # fn main() -> Result<(), froot::Error> {
    /// # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rntuple_discovery/mixed-raw.root");
    /// let file = froot::open(path)?;
    /// let ntuple = file.rntuple("events")?;
    /// for row in ntuple.rows()? {
    ///     let row = row?;
    ///     println!("{}: {}", row.entry(), row.get::<i32>("event")?);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn rows(&self) -> Result<Rows<RNTupleBatches<'_, 'a, S>>, Error> {
        Ok(Rows::new(self.batches()?))
    }

    /// Read all fields in batches. Each field covers the same entries within a batch.
    pub fn batches(&self) -> Result<RNTupleBatches<'_, 'a, S>, Error> {
        if self.schema().is_empty() {
            return Ok(RNTupleBatches {
                reader: Some(ProjectionReader {
                    ntuple: self,
                    schema: self.schema().clone(),
                    readers: BudgetArray::empty_slots(&self.file.memory_budget(), 0)?,
                    cache: None,
                    lead: 0,
                    next: 0,
                    cap: BATCH_ROWS,
                }),
            });
        }
        self.scan(self.schema().fields().map(Ok))?.batches()
    }

    /// Select top-level fields in caller order by their literal stored names.
    pub fn select(
        &self,
        names: impl IntoIterator<IntoIter: ExactSizeIterator, Item: AsRef<[u8]>>,
    ) -> Result<RNTupleSelection<'_, 'a, S>, Error> {
        self.scan(
            names
                .into_iter()
                .map(|name| named_field(self.schema(), name.as_ref())),
        )
    }

    /// Read one scalar field as values or batches.
    ///
    /// `T` must match the stored type. Iterate directly for individual values
    /// or call `batches()` to borrow slices.
    pub fn field<T: Scalar>(
        &self,
        name: impl AsRef<[u8]>,
    ) -> Result<RNTupleFieldScan<'_, 'a, S, T>, Error> {
        let field = named_field(self.schema(), name.as_ref())?;
        if field.shape() != Some(Shape::Primitive(T::TYPE)) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "stored field does not match the requested scalar type",
            ));
        }
        Ok(RNTupleFieldScan {
            selection: self.scan(std::iter::once(Ok(field)))?,
            marker: PhantomData,
        })
    }

    fn scan(
        &self,
        fields: impl ExactSizeIterator<Item = Result<FieldHandle, Error>>,
    ) -> Result<RNTupleSelection<'_, 'a, S>, Error> {
        let budget = self.file.memory_budget();
        if fields.len() == 0 {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "empty RNTuple projection",
            ));
        }
        let mut plans =
            BudgetArray::<Option<FieldPlan<'_, 'a, S>>>::empty_slots(&budget, fields.len())?;
        for (index, field) in fields.enumerate() {
            let field = field?;
            let plans = plans.as_mut_slice();
            if index >= plans.len() {
                return Err(bad_count());
            }
            if plans[..index]
                .iter()
                .flatten()
                .any(|plan| plan.read.field().same(&field))
            {
                return Err(Error::codec(
                    ErrorKind::InvalidRequest,
                    "duplicate RNTuple field",
                ));
            }
            let read = self.prepare(&field)?;
            let compact = field
                .children()
                .is_some()
                .then(|| {
                    let charge = budget
                        .reserve((size_of::<CompactField>() + 2 * size_of::<usize>()) as u64)?;
                    Ok::<_, Error>(Rc::new(CompactField {
                        layout: MemberSelection::whole(&field, &budget)?,
                        _charge: charge,
                    }))
                })
                .transpose()?;
            plans[index] = Some(FieldPlan { read, compact });
        }
        if plans.as_slice().last().is_some_and(Option::is_none) {
            return Err(bad_count());
        }
        let schema = Schema::projection(
            &budget,
            self.schema().dataset_name(),
            &[],
            plans.as_slice().iter().flatten().map(FieldPlan::output),
        )?;
        Ok(RNTupleSelection {
            ntuple: self,
            schema,
            plans,
        })
    }
}

fn bad_count() -> Error {
    Error::codec(
        ErrorKind::InvalidRequest,
        "incorrect RNTuple field selection count",
    )
}

struct FieldPlan<'r, 'a, S> {
    read: RNTuplePreparedRead<'r, 'a, S>,
    compact: Option<Rc<CompactField>>,
}

struct CompactField {
    layout: MemberSelection,
    _charge: Reservation,
}

impl<S: ByteSource> FieldPlan<'_, '_, S> {
    fn output(&self) -> &FieldHandle {
        self.compact
            .as_ref()
            .map_or(self.read.field(), |compact| &compact.layout.field)
    }
}

/// An ordered RNTuple projection with automatic batch sizing.
pub struct RNTupleSelection<'r, 'a, S> {
    ntuple: &'r RNTuple<'a, S>,
    schema: Schema,
    plans: BudgetArray<Option<FieldPlan<'r, 'a, S>>>,
}

impl<'r, 'a, S: ByteSource> RNTupleSelection<'r, 'a, S> {
    /// Scan the selected fields together in original entry order.
    pub fn batches(&self) -> Result<RNTupleBatches<'r, 'a, S>, Error> {
        let budget = self.ntuple.file.memory_budget();
        let row_bytes = self.schema.row_bytes()?.max(size_of::<usize>());
        let target = BATCH_BYTES.max(row_bytes);
        let mut readers = BudgetArray::empty_slots(&budget, self.schema.len())?;
        for (slot, plan) in readers
            .as_mut_slice()
            .iter_mut()
            .zip(self.plans.as_slice().iter().flatten())
        {
            *slot = Some(FieldReader {
                read: plan
                    .read
                    .reader(0..self.ntuple.entries(), BATCH_ROWS, target)?,
                compact: plan.compact.clone(),
            });
        }
        // Native structural decoders return the current cluster's portion.
        // Decode one of them first to fix the common end for every field.
        let lead = readers
            .as_slice()
            .iter()
            .flatten()
            .position(|field| field.read.cluster_bounded())
            .unwrap_or(0);
        let cap = BATCH_ROWS.min(target / row_bytes);
        let cache = if self.ntuple.entries() > cap as u64
            && readers
                .as_slice()
                .iter()
                .flatten()
                .any(|r| r.read.is_fixed())
        {
            ScanCache::new(&budget, self.schema.len(), BATCH_BYTES)?
        } else {
            None
        };
        Ok(RNTupleBatches {
            reader: Some(ProjectionReader {
                ntuple: self.ntuple,
                schema: self.schema.clone(),
                readers,
                lead,
                next: 0,
                cap,
                cache,
            }),
        })
    }

    /// Iterate over the rows of the selected fields in original entry order.
    pub fn rows(&self) -> Result<Rows<RNTupleBatches<'r, 'a, S>>, Error> {
        Ok(Rows::new(self.batches()?))
    }
}

struct FieldReader<'r, 'a, S> {
    read: RNTupleBatchReader<'r, 'a, S>,
    compact: Option<Rc<CompactField>>,
}

impl<S: ByteSource> FieldReader<'_, '_, S> {
    fn decode(
        &self,
        count: usize,
        cache: Option<&mut FieldCache>,
    ) -> Result<(EventBatch, Progress), Error> {
        self.read
            .decode(count, cache)
            .and_then(|(batch, progress)| {
                let batch = match &self.compact {
                    Some(compact) => {
                        let layout = &compact.layout;
                        batch.retain_record_members(&layout.field, layout.sources.as_slice())?
                    }
                    None => batch,
                };
                Ok((batch, progress))
            })
            .map_err(|error| self.read.attribute(error, count))
    }
}

struct ProjectionReader<'r, 'a, S> {
    ntuple: &'r RNTuple<'a, S>,
    schema: Schema,
    readers: BudgetArray<Option<FieldReader<'r, 'a, S>>>,
    cache: Option<ScanCache>,
    lead: usize,
    next: u64,
    cap: usize,
}

impl<S: ByteSource> ProjectionReader<'_, '_, S> {
    fn next_batch(&mut self) -> Result<Option<EventBatch>, Error> {
        if self.next == self.ntuple.entries() {
            return Ok(None);
        }
        let (count, result) = fit_batch(self.next..self.ntuple.entries(), self.cap, |count| {
            match self.decode(count) {
                // Drop all optional storage before shortening the batch. No
                // field advances until the complete projection is published.
                Err(error)
                    if error.kind == ErrorKind::ResourceLimit && self.cache.take().is_some() =>
                {
                    self.decode(count)
                }
                result => result,
            }
        });
        let (batch, mut progress) = result.map_err(|mut error| {
            error.read_context.get_or_insert_with(|| ReadContext {
                dataset_key_offset: self.ntuple.key_offset,
                field_index: None,
                entries: Some(self.next..self.next + count as u64),
                accounting: self.ntuple.file.accounting(),
            });
            error
        })?;
        self.next = batch.entry_range().end;
        for (reader, progress) in self
            .readers
            .as_mut_slice()
            .iter_mut()
            .flatten()
            .zip(progress.as_mut_slice())
        {
            reader
                .read
                .accept(self.next, progress.take().expect("decoded field progress"));
        }
        Ok(Some(batch))
    }

    fn decode(
        &mut self,
        count: usize,
    ) -> Result<(EventBatch, BudgetArray<Option<Progress>>), Error> {
        let ntuple = self.ntuple;
        let budget = ntuple.file.memory_budget();
        ntuple
            .file
            .check_cancelled("reading RNTuple projection", ntuple.key_offset)?;
        let charge = EventBatch::reserve_control(&budget)?;
        let mut columns = BudgetArray::empty_slots(&budget, self.schema.len())?;
        let mut progress = BudgetArray::empty_slots(&budget, self.schema.len())?;
        if self.schema.is_empty() {
            return Ok((
                EventBatch::entry_only(self.schema.clone(), self.next, count, charge),
                progress,
            ));
        }
        let readers = self.readers.as_slice();
        let (first, step) = readers[self.lead]
            .as_ref()
            .expect("lead RNTuple field")
            .decode(
                count,
                self.cache.as_mut().map(|cache| cache.field(self.lead)),
            )?;
        let entries = first.entry_range();
        let count = first.len();
        columns.as_mut_slice()[self.lead] = Some(first);
        progress.as_mut_slice()[self.lead] = Some(step);
        for (index, reader) in readers.iter().flatten().enumerate() {
            if index == self.lead {
                continue;
            }
            let (batch, step) =
                reader.decode(count, self.cache.as_mut().map(|cache| cache.field(index)))?;
            if batch.entry_range() != entries {
                return Err(Error::new(
                    ErrorKind::Malformed,
                    "unaligned RNTuple fields",
                    ntuple.key_offset,
                    0,
                ));
            }
            columns.as_mut_slice()[index] = Some(batch);
            progress.as_mut_slice()[index] = Some(step);
        }
        ntuple
            .file
            .check_cancelled("publishing RNTuple projection", ntuple.key_offset)?;
        let field = self
            .schema
            .field_at(0)
            .expect("nonempty RNTuple projection");
        Ok((
            EventBatch::projection(field, self.next, count, columns, None, charge),
            progress,
        ))
    }
}

/// An owned batch of aligned RNTuple fields.
pub struct RNTupleBatch(EventBatch);

impl RNTupleBatch {
    /// Borrow a selected scalar field by its literal stored name.
    pub fn field<T: Scalar>(&self, name: impl AsRef<[u8]>) -> Result<&[T], Error> {
        T::column(self.field_column(name)?)
    }

    /// Inspect any selected field, including records and collections.
    pub fn field_column(&self, name: impl AsRef<[u8]>) -> Result<Column<'_>, Error> {
        self.0.column(&named_field(self.0.schema(), name.as_ref())?)
    }
}

impl Deref for RNTupleBatch {
    type Target = EventBatch;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<RNTupleBatch> for EventBatch {
    fn from(batch: RNTupleBatch) -> Self {
        batch.0
    }
}

/// A fallible iterator over aligned RNTuple batches.
pub struct RNTupleBatches<'r, 'a, S> {
    reader: Option<ProjectionReader<'r, 'a, S>>,
}

impl<S: ByteSource> Iterator for RNTupleBatches<'_, '_, S> {
    type Item = Result<RNTupleBatch, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let result = self.reader.as_mut()?.next_batch();
        if !matches!(result, Ok(Some(_))) {
            self.reader = None;
        }
        result.transpose().map(|batch| batch.map(RNTupleBatch))
    }
}

impl<S: ByteSource> FusedIterator for RNTupleBatches<'_, '_, S> {}

/// A checked single-field scan that yields values or batches.
pub struct RNTupleFieldScan<'r, 'a, S, T> {
    selection: RNTupleSelection<'r, 'a, S>,
    marker: PhantomData<T>,
}

impl<'r, 'a, S: ByteSource, T: Scalar> RNTupleFieldScan<'r, 'a, S, T> {
    /// Scan the field in automatic batches with their original entry ranges.
    pub fn batches(
        &self,
    ) -> Result<impl Iterator<Item = Result<ScalarBatch<T>, Error>> + use<'r, 'a, S, T>, Error>
    {
        Ok(self
            .selection
            .batches()?
            .map(|batch| ScalarBatch::new(batch?.into())))
    }
}

impl<'r, 'a, S: ByteSource, T: Scalar> IntoIterator for RNTupleFieldScan<'r, 'a, S, T> {
    type Item = Result<T, Error>;
    type IntoIter = ScalarValues<T, RNTupleBatches<'r, 'a, S>>;

    fn into_iter(self) -> Self::IntoIter {
        ScalarValues::new(self.selection.batches())
    }
}
