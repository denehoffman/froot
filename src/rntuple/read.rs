use super::{
    RNTuple, RNTupleClusterGroup, RNTuplePhysicalColumn,
    layout::Header,
    pages::{I32_WIDTH, Page, PageList},
};
use crate::{
    Error, ErrorKind, EventBatch, FieldHandle, MemoryBudget, PrimitiveType, ReadContext,
    Reservation, RootFile, Schema, Shape,
    batch::{BatchScalar, fit_batch},
    io::ByteSource,
    resources::BudgetArray,
};
use std::ops::Range;

#[derive(Clone, Copy)]
enum ColumnCandidate {
    Empty,
    Scalar(RNTuplePhysicalColumn),
    Unsupported,
}

pub(super) struct ReadSchema {
    pub(super) schema: Schema,
    columns: BudgetArray<Option<RNTuplePhysicalColumn>>,
}

impl ReadSchema {
    pub(super) fn build<S: ByteSource>(
        file: &RootFile<S>,
        header: &Header,
        key_offset: u64,
    ) -> Result<Self, Error> {
        let bytes = header.bytes.as_slice();
        let fields = header.fields.as_slice();
        let budget = file.memory_budget();
        let mut candidates =
            BudgetArray::filled(&budget, fields.len(), ColumnCandidate::Empty, key_offset)?;
        for &column in header.columns.as_slice() {
            file.check_cancelled("binding RNTuple schema columns", key_offset)?;
            let candidate = &mut candidates.as_mut_slice()[column.field.index() as usize];
            *candidate = if matches!(candidate, ColumnCandidate::Empty)
                && column.type_code == super::INT32_COLUMN
                && column.representation_index == 0
            {
                ColumnCandidate::Scalar(column)
            } else {
                ColumnCandidate::Unsupported
            };
        }
        for parent in fields.iter().filter_map(|field| field.parent) {
            candidates.as_mut_slice()[parent.index() as usize] = ColumnCandidate::Unsupported;
        }
        let top_level = || fields.iter().filter(|field| field.parent.is_none());
        let mut columns = BudgetArray::filled(&budget, top_level().count(), None, key_offset)?;
        for (field, selected) in top_level().zip(columns.as_mut_slice()) {
            if field.is_native_i32(bytes)
                && let ColumnCandidate::Scalar(column) =
                    candidates.as_slice()[field.id.index() as usize]
            {
                *selected = Some(column);
            }
        }
        let schema = Schema::build(
            &budget,
            header.name.get(bytes).as_bytes(),
            &[],
            top_level().zip(columns.as_slice()).map(|(field, column)| {
                let shape = column.map(|_| Shape::Primitive(PrimitiveType::I32));
                (field.name.bytes(bytes), shape, std::iter::empty())
            }),
        )?;
        Ok(Self { schema, columns })
    }

    pub(super) fn has_readable_fields(&self) -> bool {
        self.columns.as_slice().iter().any(Option::is_some)
    }
}

impl<'a, S: ByteSource> RNTuple<'a, S> {
    /// Bind a top-level logical field to an admitted native i32 column.
    pub fn prepare(&self, field: &FieldHandle) -> Result<RNTuplePreparedRead<'_, 'a, S>, Error> {
        self.file
            .check_cancelled("preparing RNTuple field", self.key_offset)?;
        if !self.schema().owns(field) {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "field belongs to another schema",
                self.key_offset,
                0,
            ));
        }
        let column = self.read_schema.columns.as_slice()[field.index].ok_or_else(|| {
            Error::new(
                ErrorKind::Unsupported,
                "field has no admitted RNTuple i32 representation",
                self.key_offset,
                0,
            )
        })?;
        Ok(RNTuplePreparedRead {
            ntuple: self,
            field: field.clone(),
            column,
        })
    }
}

/// One shared logical field resolved to a physical column in a finalized RNTuple.
pub struct RNTuplePreparedRead<'r, 'a, S> {
    ntuple: &'r RNTuple<'a, S>,
    field: FieldHandle,
    column: RNTuplePhysicalColumn,
}

impl<'r, 'a, S: ByteSource> RNTuplePreparedRead<'r, 'a, S> {
    pub fn field(&self) -> &FieldHandle {
        &self.field
    }

    pub fn physical_column(&self) -> RNTuplePhysicalColumn {
        self.column
    }

    /// Create a reader over global entries with independent event and byte targets.
    pub fn reader(
        &self,
        range: Range<u64>,
        event_cap: usize,
        byte_target: usize,
    ) -> Result<RNTupleBatchReader<'r, 'a, S>, Error> {
        let ntuple = self.ntuple;
        ntuple
            .file
            .check_cancelled("creating RNTuple batch reader", ntuple.key_offset)?;
        if range.start > range.end
            || range.end > ntuple.entries()
            || event_cap == 0
            || byte_target < I32_WIDTH
        {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "invalid entry range or batch targets",
                ntuple.key_offset,
                0,
            ));
        }
        let charge = ntuple.file.memory_budget().reserve_at(
            size_of::<RNTupleBatchReader<'r, 'a, S>>() as u64,
            "RNTuple batch reader",
            ntuple.key_offset,
        )?;
        Ok(RNTupleBatchReader {
            ntuple,
            field: self.field.clone(),
            column: self.column,
            next: range.start,
            end: range.end,
            cap: event_cap.min(byte_target / I32_WIDTH),
            previous_page: None,
            failed: false,
            _charge: charge,
        })
    }
}

/// Ordered reading of an RNTuple field into immutable, retained event batches.
pub struct RNTupleBatchReader<'r, 'a, S> {
    ntuple: &'r RNTuple<'a, S>,
    field: FieldHandle,
    column: RNTuplePhysicalColumn,
    next: u64,
    end: u64,
    cap: usize,
    previous_page: Option<Page>,
    failed: bool,
    _charge: Reservation,
}

impl<S: ByteSource> RNTupleBatchReader<'_, '_, S> {
    /// Global entry where the next batch starts, including after an error.
    pub fn next_entry(&self) -> u64 {
        self.next
    }

    /// Iterate until completion or the first error. Resource pressure can be
    /// retried on the reader after the iterator is dropped.
    pub fn batches(&mut self) -> impl Iterator<Item = Result<EventBatch, Error>> + '_ {
        let mut stopped = false;
        std::iter::from_fn(move || {
            if stopped {
                return None;
            }
            let next = self.try_next_batch();
            stopped = !matches!(next, Ok(Some(_)));
            next.transpose()
        })
    }

    pub fn try_next_batch(&mut self) -> Result<Option<EventBatch>, Error> {
        if self.failed || self.next == self.end {
            return Ok(None);
        }
        let (count, result) = fit_batch(self.next..self.end, self.cap, |count| self.decode(count));
        let range = self.next..self.next + count as u64;
        match result {
            Ok((batch, last_page)) => {
                self.next = range.end;
                self.previous_page = Some(last_page);
                Ok(Some(batch))
            }
            Err(mut error) => {
                self.failed = error.kind != ErrorKind::ResourceLimit;
                error.read_context = Some(ReadContext {
                    dataset_key_offset: self.ntuple.key_offset,
                    field_index: Some(self.field.index),
                    entries: Some(range),
                    accounting: self.ntuple.file.accounting(),
                });
                Err(error)
            }
        }
    }

    fn decode(&self, count: usize) -> Result<(EventBatch, Page), Error> {
        let file = self.ntuple.file;
        file.check_cancelled("reading RNTuple batch", self.ntuple.key_offset)?;
        let budget = file.memory_budget();
        let end = self.next + count as u64;
        let mut plan = PagePlan {
            storage: None,
            len: 0,
            max_pages: count,
        };
        let groups = self.ntuple.cluster_groups();
        let first =
            groups.partition_point(|group| group.first_entry + group.entry_span <= self.next);
        for group in &groups[first..] {
            if group.first_entry >= end {
                break;
            }
            self.plan_group(group, self.next..end, &mut plan, &budget)?;
        }
        let pages = plan.validated(self.previous_page)?;
        let missing = || {
            Error::new(
                ErrorKind::Malformed,
                "RNTuple pages do not cover requested entries",
                self.ntuple.key_offset,
                0,
            )
        };
        let &last = pages.last().ok_or_else(missing)?;
        if pages[0].first > self.next
            || last.end < end
            || pages.windows(2).any(|pair| pair[0].end != pair[1].first)
        {
            return Err(missing());
        }
        let charge = EventBatch::reserve_control(&budget)?;
        let mut values = BudgetArray::filled(&budget, count, 0i32, self.ntuple.key_offset)?;
        for &page in pages {
            let first = self.next.max(page.first);
            let last = end.min(page.end);
            let decoded = page.read(file)?;
            let from = (first - page.first) as usize * I32_WIDTH;
            let to = (last - page.first) as usize * I32_WIDTH;
            let target = (first - self.next) as usize..(last - self.next) as usize;
            let (packed, remainder) = decoded.as_slice()[from..to].as_chunks::<I32_WIDTH>();
            debug_assert!(remainder.is_empty());
            for (value, &packed) in values.as_mut_slice()[target].iter_mut().zip(packed) {
                *value = i32::from_le_bytes(packed);
            }
        }
        file.check_cancelled("publishing RNTuple batch", self.ntuple.key_offset)?;
        Ok((
            EventBatch::new(
                self.field.clone(),
                self.next,
                BatchScalar::I32(values),
                charge,
            ),
            last,
        ))
    }

    fn plan_group(
        &self,
        group: &RNTupleClusterGroup,
        entries: Range<u64>,
        plan: &mut PagePlan,
        budget: &MemoryBudget,
    ) -> Result<(), Error> {
        let extent = group.page_list;
        let file = self.ntuple.file;
        let bytes = extent.read(file)?;
        let mut list = PageList::open(bytes.as_slice(), group, &self.ntuple.header)
            .map_err(|error| extent.attribute(error))?;
        while let Some(cluster) = list
            .next_cluster()
            .map_err(|error| extent.attribute(error))?
        {
            file.check_cancelled("reading RNTuple cluster", extent.offset)?;
            if cluster.entries.end <= entries.start {
                continue;
            }
            if cluster.entries.start >= entries.end {
                break;
            }
            let cluster_pages = cluster
                .i32_pages(self.ntuple, self.column.id)
                .map_err(|error| extent.attribute(error))?;
            let pages = cluster_pages.as_slice();
            let start = pages.partition_point(|page| page.end <= entries.start);
            let end = pages.partition_point(|page| page.first < entries.end);
            plan.extend(&pages[start..end], budget, extent.offset)?;
        }
        Ok(())
    }
}

/// Retain only the necessary page locations across groups. The group envelopes
/// and cluster locations are released before fetching the first page.
struct PagePlan {
    storage: Option<BudgetArray<Page>>,
    len: usize,
    max_pages: usize,
}

impl PagePlan {
    fn extend(&mut self, pages: &[Page], budget: &MemoryBudget, offset: u64) -> Result<(), Error> {
        let end = self
            .len
            .checked_add(pages.len())
            .filter(|&end| end <= self.max_pages)
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Malformed,
                    "RNTuple batch has more pages than entries",
                    offset,
                    0,
                )
            })?;
        let capacity = self
            .storage
            .as_ref()
            .map_or(0, |saved| saved.as_slice().len());
        if end > capacity {
            let capacity = end.max(capacity.saturating_mul(2).min(self.max_pages));
            let mut storage = BudgetArray::filled(budget, capacity, Page::default(), offset)?;
            if let Some(saved) = &self.storage {
                storage.as_mut_slice()[..self.len].copy_from_slice(&saved.as_slice()[..self.len]);
            }
            self.storage = Some(storage);
        }
        if let Some(storage) = &mut self.storage {
            storage.as_mut_slice()[self.len..end].copy_from_slice(pages);
        }
        self.len = end;
        Ok(())
    }

    fn validated(&mut self, previous: Option<Page>) -> Result<&[Page], Error> {
        let Some(storage) = &mut self.storage else {
            return Ok(&[]);
        };
        let pages = &mut storage.as_mut_slice()[..self.len];
        Page::validate_extents(pages)?;
        if let Some(previous) = previous {
            for &page in pages.iter() {
                previous.check_overlap(page)?;
            }
        }
        Ok(pages)
    }
}
