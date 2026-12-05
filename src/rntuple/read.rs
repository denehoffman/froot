use super::{
    RNTuple, RNTupleClusterGroup, RNTuplePhysicalColumn,
    pages::{Page, PageList},
    read_schema::Selection,
};
use crate::{
    Error, ErrorKind, EventBatch, FieldHandle, MemoryBudget, ReadContext, Reservation,
    batch::fit_batch, io::ByteSource, primitive::PrimitiveColumn, resources::BudgetArray,
};
use std::ops::Range;

impl<'a, S: ByteSource> RNTuple<'a, S> {
    /// Bind a top-level logical field to its admitted native column.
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
        let selection = self.read_schema.columns.as_slice()[field.index].ok_or_else(|| {
            Error::new(
                ErrorKind::Unsupported,
                "field has no admitted native RNTuple representation",
                self.key_offset,
                0,
            )
        })?;
        Ok(RNTuplePreparedRead {
            ntuple: self,
            field: field.clone(),
            selection,
        })
    }
}

/// One shared logical field resolved to a physical column in a finalized RNTuple.
pub struct RNTuplePreparedRead<'r, 'a, S> {
    ntuple: &'r RNTuple<'a, S>,
    field: FieldHandle,
    selection: Selection,
}

impl<'r, 'a, S: ByteSource> RNTuplePreparedRead<'r, 'a, S> {
    pub fn field(&self) -> &FieldHandle {
        &self.field
    }

    pub fn physical_column(&self) -> RNTuplePhysicalColumn {
        self.selection.column
    }

    /// Resolve an application mapping against this field's shared schema.
    pub fn prepare_mapping<M: crate::EventMapping>(
        &self,
    ) -> Result<crate::PreparedMapping<M>, Error> {
        crate::PreparedMapping::new(
            &self.field,
            ReadContext {
                dataset_key_offset: self.ntuple.key_offset,
                field_index: Some(self.field.index),
                entries: None,
                accounting: self.ntuple.file.accounting(),
            },
            self.ntuple.file.memory_budget(),
        )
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
        let row_bytes = self.selection.native.primitive.width() * self.selection.elements;
        if range.start > range.end
            || range.end > ntuple.entries()
            || event_cap == 0
            || byte_target < row_bytes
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
            selection: self.selection,
            next: range.start,
            end: range.end,
            cap: event_cap.min(byte_target / row_bytes),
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
    selection: Selection,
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
        let elements = self.selection.element_range(self.next..end);
        let element_count = count * self.selection.elements;
        let mut plan = PagePlan {
            storage: None,
            len: 0,
            max_pages: element_count,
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
        if pages[0].first > elements.start
            || last.end < elements.end
            || pages.windows(2).any(|pair| pair[0].end != pair[1].first)
        {
            return Err(missing());
        }
        let charge = EventBatch::reserve_control(&budget)?;
        let native = self.selection.native;
        let mut values = PrimitiveColumn::new(&budget, native.primitive, element_count)?;
        for &page in pages {
            let first = elements.start.max(page.first);
            let last = elements.end.min(page.end);
            let decoded = page.read(file, native)?;
            let from = (first - page.first) as usize;
            let to = (last - page.first) as usize;
            native.unpack(
                decoded.as_slice(),
                from..to,
                &mut values,
                (first - elements.start) as usize,
            );
        }
        file.check_cancelled("publishing RNTuple batch", self.ntuple.key_offset)?;
        Ok((
            EventBatch::new(self.field.clone(), self.next, values, charge),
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
        let elements = self.selection.element_range(entries.clone());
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
                .pages(self.ntuple, self.selection)
                .map_err(|error| extent.attribute(error))?;
            let pages = cluster_pages.as_slice();
            let start = pages.partition_point(|page| page.end <= elements.start);
            let end = pages.partition_point(|page| page.first < elements.end);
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
                    "RNTuple batch has more pages than elements",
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
