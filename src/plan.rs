use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use crate::batch::Batch;
use crate::selection::{FieldLayout, SelectionColumn};
use crate::tree::{BranchSnapshot, PrimitiveKind};
use crate::{ErrorContext, Result};

/// Planned disjoint batches derived from a [`crate::Selection`].
///
/// A `SelectionPlan` partitions the remaining entries of a selection into
/// fixed-size chunks without decoding them immediately. Each planned batch can
/// later be materialized with [`PlannedBatch::read`], which reuses the same
/// decode path as [`crate::Selection::batches`].
///
/// This API is intended for user-managed scheduling, including custom thread
/// pools or work queues. Planned batches require a path-backed file opened
/// with [`crate::File::open`]. Reader-backed files opened with
/// [`crate::File::from_reader`] cannot use this API because each planned
/// batch may need to reopen the file later by path.
#[derive(Clone, Debug)]
pub struct SelectionPlan {
    inner: Arc<SelectionPlanInner>,
}

impl SelectionPlan {
    pub(crate) fn new(
        tree_path: String,
        file_path: PathBuf,
        next_entry: u64,
        remaining_entries: usize,
        entries_per_batch: usize,
        columns: Vec<PlannedColumnSpec>,
    ) -> Self {
        Self {
            inner: Arc::new(SelectionPlanInner {
                tree_path,
                file_path,
                next_entry,
                remaining_entries,
                entries_per_batch,
                columns,
            }),
        }
    }

    /// Returns the configured maximum entries per planned batch.
    #[must_use]
    pub fn entries_per_batch(&self) -> usize {
        self.inner.entries_per_batch
    }

    /// Returns the number of planned batches.
    #[must_use]
    pub fn batch_count(&self) -> usize {
        self.inner.batch_count()
    }

    /// Returns `true` when the plan contains no batches.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.batch_count() == 0
    }

    /// Returns one planned batch by index.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.tree("Events")?;
    /// let plan = tree.select(["px", "py"])?.plan_batches(1024)?;
    /// let first = plan.batch(0).unwrap();
    /// let batch = first.read()?;
    /// # let _ = batch;
    /// # Ok::<(), froot::Error>(())
    /// ```
    #[must_use]
    pub fn batch(&self, index: usize) -> Option<PlannedBatch> {
        let (entry_start, entry_count) = self.inner.batch_bounds(index)?;
        Some(PlannedBatch {
            plan: Arc::clone(&self.inner),
            index,
            entry_start,
            entry_count,
        })
    }

    /// Iterates the planned batches in order.
    #[must_use]
    pub fn batches(&self) -> PlannedBatches {
        PlannedBatches {
            plan: self.clone(),
            next_index: 0,
        }
    }
}

/// One deferred batch read from a [`SelectionPlan`].
#[derive(Clone, Debug)]
pub struct PlannedBatch {
    plan: Arc<SelectionPlanInner>,
    index: usize,
    entry_start: u64,
    entry_count: usize,
}

impl PlannedBatch {
    /// Returns the zero-based batch index within the originating plan.
    #[must_use]
    pub fn index(&self) -> usize {
        self.index
    }

    /// Returns the zero-based entry index of the first entry in the batch.
    #[must_use]
    pub fn entry_start(&self) -> u64 {
        self.entry_start
    }

    /// Returns the number of entries assigned to the batch.
    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.entry_count
    }

    /// Returns the batch entry range as a zero-based half-open interval.
    #[must_use]
    pub fn entry_range(&self) -> Range<u64> {
        self.entry_start
            ..self
                .entry_start
                .saturating_add(u64::try_from(self.entry_count).unwrap_or(u64::MAX))
    }

    /// Reads the planned batch into the standard [`crate::Batch`] value.
    pub fn read(&self) -> Result<Batch> {
        self.plan.read_batch_at(self.entry_start, self.entry_count)
    }
}

/// Iterator over [`PlannedBatch`] values from a [`SelectionPlan`].
#[derive(Clone, Debug)]
pub struct PlannedBatches {
    plan: SelectionPlan,
    next_index: usize,
}

impl Iterator for PlannedBatches {
    type Item = PlannedBatch;

    fn next(&mut self) -> Option<Self::Item> {
        let planned = self.plan.batch(self.next_index)?;
        self.next_index = self.next_index.saturating_add(1);
        Some(planned)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.plan.batch_count().saturating_sub(self.next_index);
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for PlannedBatches {}

#[derive(Debug)]
struct SelectionPlanInner {
    tree_path: String,
    file_path: PathBuf,
    next_entry: u64,
    remaining_entries: usize,
    entries_per_batch: usize,
    columns: Vec<PlannedColumnSpec>,
}

impl SelectionPlanInner {
    fn batch_count(&self) -> usize {
        if self.remaining_entries == 0 {
            0
        } else {
            self.remaining_entries
                .saturating_add(self.entries_per_batch - 1)
                / self.entries_per_batch
        }
    }

    fn batch_bounds(&self, batch_index: usize) -> Option<(u64, usize)> {
        if batch_index >= self.batch_count() {
            return None;
        }

        let entry_start = self.next_entry.saturating_add(
            u64::try_from(batch_index.saturating_mul(self.entries_per_batch)).unwrap_or(u64::MAX),
        );
        let consumed = batch_index.saturating_mul(self.entries_per_batch);
        let entry_count = self
            .remaining_entries
            .saturating_sub(consumed)
            .min(self.entries_per_batch);
        Some((entry_start, entry_count))
    }

    fn read_batch_at(&self, entry_start: u64, entry_count: usize) -> Result<Batch> {
        let mut columns = Vec::with_capacity(self.columns.len());
        for column in &self.columns {
            let mut reopened =
                SelectionColumn::reopen_from_plan(column, self.file_path.clone(), entry_start)?;
            columns.push(reopened.next_batch_column(entry_start, entry_count)?);
        }

        Ok(Batch::new(
            entry_start,
            entry_count,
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

#[derive(Clone, Debug)]
pub(crate) struct PlannedColumnSpec {
    name: String,
    type_name: &'static str,
    layout: FieldLayout,
    primitive: Option<PrimitiveKind>,
    context: ErrorContext,
    snapshot: BranchSnapshot,
}

impl PlannedColumnSpec {
    pub(crate) fn new(
        name: String,
        type_name: &'static str,
        layout: FieldLayout,
        primitive: Option<PrimitiveKind>,
        context: ErrorContext,
        snapshot: BranchSnapshot,
    ) -> Self {
        Self {
            name,
            type_name,
            layout,
            primitive,
            context,
            snapshot,
        }
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn type_name(&self) -> &'static str {
        self.type_name
    }

    pub(crate) fn layout(&self) -> FieldLayout {
        self.layout
    }

    pub(crate) fn primitive(&self) -> Option<PrimitiveKind> {
        self.primitive
    }

    pub(crate) fn context(&self) -> &ErrorContext {
        &self.context
    }

    pub(crate) fn snapshot(&self) -> &BranchSnapshot {
        &self.snapshot
    }
}
