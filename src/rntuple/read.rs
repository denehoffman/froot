use super::{
    RNTuple, RNTupleClusterGroup, RNTupleFieldId, RNTuplePhysicalColumn,
    attributes::AttributeRead,
    cache::FieldCache,
    columns::belongs_to,
    composites::{self, ColumnTail},
    pages::{Page, PageList},
    parallel::{OrderedPages, PageFetch},
    projection::MemberProjection,
    read_schema::{FixedSelection, Selection},
    strings::{self, PageTails},
};
use crate::{
    Error, ErrorKind, EventBatch, FieldHandle, MemoryBudget, ParallelOptions, ReadContext,
    Reservation, batch::fit_batch, io::ByteSource, primitive::PrimitiveColumn,
    resources::BudgetArray,
};
use std::{ops::Range, rc::Rc};

impl<'a, S: ByteSource> RNTuple<'a, S> {
    /// Prepare a read plan for one top-level field and its native columns.
    pub fn prepare(&self, field: &FieldHandle) -> Result<RNTuplePreparedRead<'_, 'a, S>, Error> {
        self.file
            .check_cancelled("preparing RNTuple field", self.key_offset)?;
        if !self.schema().contains(0, field) {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "field is outside this RNTuple's top-level schema",
                self.key_offset,
                0,
            ));
        }
        let logical = self.read_schema.fields.as_slice()[field.index];
        let selection = logical.selection.ok_or_else(|| {
            if let Some(error) = self.read_schema.collection_probe_error(logical.source) {
                return error;
            }
            let stored = self.header.fields.as_slice()[logical.source];
            let reason = if stored.role == super::RNTupleFieldRole::Streamer {
                "RNTuple streamed field has no exact qualified decoder"
            } else {
                "field has no admitted RNTuple representation"
            };
            Error::new(ErrorKind::Unsupported, reason, self.key_offset, 0)
        })?;
        Ok(RNTuplePreparedRead {
            ntuple: self,
            field: field.clone(),
            selection,
            members: None,
        })
    }
}

/// One shared logical field resolved to its physical dependencies in a finalized RNTuple.
pub struct RNTuplePreparedRead<'r, 'a, S> {
    ntuple: &'r RNTuple<'a, S>,
    field: FieldHandle,
    pub(super) selection: Selection,
    pub(super) members: Option<Rc<MemberProjection>>,
}

impl<'r, 'a, S: ByteSource> RNTuplePreparedRead<'r, 'a, S> {
    pub fn field(&self) -> &FieldHandle {
        self.members
            .as_ref()
            .map_or(&self.field, |members| &members.layout.field)
    }

    /// On-disk field ID for a logical handle within this plan.
    pub fn source_field_id(&self, field: &FieldHandle) -> Result<RNTupleFieldId, Error> {
        let invalid = || {
            Error::codec(
                ErrorKind::InvalidHandle,
                "field is outside this RNTuple selection",
            )
        };
        if !self.field().schema().owns(field) {
            return Err(invalid());
        }
        let fields = self.ntuple.read_schema.fields.as_slice();
        let source = self.members.as_ref().map_or(field.index, |members| {
            members.layout.sources.as_slice()[field.index]
        });
        let stored = self
            .ntuple
            .read_schema
            .logical_field(source)
            .filter(|_| self.ntuple.schema().shape_at(source).is_some())
            .ok_or_else(invalid)?;
        let id = RNTupleFieldId(stored.source as u32);
        belongs_to(
            self.ntuple.header.fields.as_slice(),
            id,
            fields[self.field.index].source,
        )
        .then_some(id)
        .ok_or_else(invalid)
    }

    /// A bound physical column. Use `physical_columns` for dependencies and alternatives.
    pub fn physical_column(&self) -> RNTuplePhysicalColumn {
        if let Some(members) = &self.members {
            return self.ntuple.physical_columns()[members.primary().index() as usize];
        }
        self.selection
            .primary()
            .expect("ordinary RNTuple fields have a physical dependency")
    }

    /// Physical dependencies and alternatives in storage order, each reported once.
    pub fn physical_columns(&self) -> impl Iterator<Item = RNTuplePhysicalColumn> {
        let root = self.ntuple.read_schema.fields.as_slice()[self.field.index].source;
        self.ntuple
            .physical_columns()
            .iter()
            .copied()
            .filter(move |column| {
                if let Some(members) = &self.members {
                    return members.needs(self.ntuple, *column);
                }
                let fields = self.ntuple.header.fields.as_slice();
                belongs_to(fields, column.field, root)
                    || self.ntuple.alias_columns().iter().any(|alias| {
                        alias.physical == column.id && belongs_to(fields, alias.field, root)
                    })
            })
    }

    /// Resolve an application mapping against this field's shared schema.
    pub fn prepare_mapping<M: crate::EventMapping>(
        &self,
    ) -> Result<crate::PreparedMapping<M>, Error> {
        crate::PreparedMapping::new(
            self.field(),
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
        let row_bytes = match self.selection {
            Selection::Fixed(fixed) => fixed.native.primitive.width() * fixed.elements,
            Selection::Bytes(_)
            | Selection::Streamed(..)
            | Selection::Record(_)
            | Selection::Sequence(_)
            | Selection::Optional(_)
            | Selection::Variant(_)
            | Selection::Cardinality(..)
            | Selection::PrimitiveSequence { .. } => size_of::<usize>(),
        };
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
            members: self.members.clone(),
            next: range.start,
            end: range.end,
            cap: event_cap.min(byte_target / row_bytes),
            previous_pages: PageTails::default(),
            composite_tails: None,
            attribute_read: None,
            fetch: None,
            byte_target,
            failed: false,
            _charge: charge,
        })
    }
}

impl<'r, 'a, S: ByteSource + Send + Sync> RNTuplePreparedRead<'r, 'a, S> {
    /// Fetch selected pages for native fixed, byte, or ROOT-streamed fields.
    /// The source must support shared worker reads. Codec plans, expansion and
    /// ordered publication stay on the calling thread.
    ///
    /// ```compile_fail
    /// use froot::{ParallelOptions, RNTuplePreparedRead, io::MemorySource};
    /// use std::rc::Rc;
    ///
    /// fn read(plan: &RNTuplePreparedRead<'_, '_, MemorySource<Rc<[u8]>>>) {
    ///     let options = ParallelOptions::new(2, 4096).unwrap();
    ///     let _reader = plan.parallel_reader(0..4, 4, 128, options);
    /// }
    /// ```
    pub fn parallel_reader(
        &self,
        range: Range<u64>,
        event_cap: usize,
        byte_target: usize,
        options: ParallelOptions,
    ) -> Result<RNTupleBatchReader<'r, 'a, S>, Error> {
        if !matches!(
            self.selection,
            Selection::Fixed(_) | Selection::Bytes(_) | Selection::Streamed(..)
        ) {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "parallel fetch requires a native fixed, byte or streamed RNTuple field",
                self.ntuple.key_offset,
                0,
            ));
        }
        let mut reader = self.reader(range, event_cap, byte_target)?;
        reader.fetch = Some(PageFetch::new(options));
        Ok(reader)
    }
}

/// Ordered reading of an RNTuple field into immutable, retained event batches.
pub struct RNTupleBatchReader<'r, 'a, S> {
    ntuple: &'r RNTuple<'a, S>,
    field: FieldHandle,
    selection: Selection,
    members: Option<Rc<MemberProjection>>,
    next: u64,
    end: u64,
    cap: usize,
    previous_pages: PageTails,
    composite_tails: Option<BudgetArray<Option<ColumnTail>>>,
    pub(super) attribute_read: Option<AttributeRead>,
    fetch: Option<PageFetch<S>>,
    byte_target: usize,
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
        let (count, result) = fit_batch(self.next..self.end, self.cap, |count| {
            self.decode(count, None)
        });
        match result {
            Ok((batch, progress)) => {
                self.accept(batch.entry_range().end, progress);
                Ok(Some(batch))
            }
            Err(error) => {
                self.failed = error.kind != ErrorKind::ResourceLimit;
                if self.failed {
                    self.composite_tails = None;
                }
                Err(self.attribute(error, count))
            }
        }
    }

    pub(super) fn attribute(&self, mut error: Error, count: usize) -> Error {
        error.read_context = Some(ReadContext {
            dataset_key_offset: self.ntuple.key_offset,
            field_index: Some(self.field.index),
            entries: Some(self.next..self.next + count as u64),
            accounting: self.ntuple.file.accounting(),
        });
        error
    }

    pub(super) fn accept(&mut self, end: u64, progress: Progress) {
        self.next = end;
        match progress {
            Progress::Leaf(tails) => self.previous_pages = tails,
            Progress::Composite(tails) => self.composite_tails = Some(tails),
        }
    }

    pub(super) fn is_fixed(&self) -> bool {
        matches!(self.selection, Selection::Fixed(_))
    }

    pub(super) fn cluster_bounded(&self) -> bool {
        !matches!(
            self.selection,
            Selection::Fixed(_) | Selection::Bytes(_) | Selection::Streamed(..)
        )
    }

    pub(super) fn decode(
        &self,
        count: usize,
        cache: Option<&mut FieldCache>,
    ) -> Result<(EventBatch, Progress), Error> {
        self.ntuple
            .file
            .check_cancelled("decoding RNTuple batch", self.ntuple.key_offset)?;
        let entries = self.next..self.next + count as u64;
        if self.attribute_read.is_some() {
            return self.decode_composite(entries);
        }
        let mut source = self.ntuple.page_source();
        source.fetch = self.fetch.as_ref();
        match self.selection {
            Selection::Fixed(fixed) => self
                .decode_fixed(
                    count,
                    entries,
                    fixed,
                    cache.unwrap_or(&mut FieldCache::default()),
                )
                .map(|(batch, tails)| (batch, Progress::Leaf(tails))),
            Selection::Bytes(columns) => strings::decode(
                &source,
                &self.field,
                entries,
                self.byte_target,
                columns,
                self.previous_pages,
            )
            .map(|(batch, tails)| (batch, Progress::Leaf(tails))),
            Selection::Streamed(columns, index) => strings::decode_streamed(
                &source,
                &self.field,
                entries,
                self.byte_target,
                columns,
                self.ntuple
                    .read_schema
                    .decoder(index)
                    .expect("bound streamer"),
                self.previous_pages,
            )
            .map(|(batch, tails)| (batch, Progress::Leaf(tails))),
            Selection::Record(_)
            | Selection::Sequence(_)
            | Selection::Optional(_)
            | Selection::Variant(_)
            | Selection::Cardinality(..)
            | Selection::PrimitiveSequence { .. } => self.decode_composite(entries),
        }
    }

    fn decode_composite(&self, entries: Range<u64>) -> Result<(EventBatch, Progress), Error> {
        composites::decode(
            self.ntuple,
            &self.field,
            entries,
            self.byte_target,
            self.composite_tails.as_ref(),
            self.attribute_read,
            self.members.as_deref(),
        )
        .map(|(batch, tails)| (batch, Progress::Composite(tails)))
    }

    fn decode_fixed(
        &self,
        count: usize,
        entries: Range<u64>,
        fixed: FixedSelection,
        cache: &mut FieldCache,
    ) -> Result<(EventBatch, PageTails), Error> {
        let file = self.ntuple.file;
        file.check_cancelled("reading RNTuple batch", self.ntuple.key_offset)?;
        let budget = file.memory_budget();
        let elements = fixed.element_range(entries.clone());
        let element_count = count * fixed.elements;
        let mut plan = PagePlan {
            storage: None,
            len: 0,
            max_pages: element_count,
        };
        // A cached cluster is already validated for this field. A batch can
        // start in its tail and continue into one or more new clusters.
        let mut remaining = entries;
        if let Some((end, index)) = cache.index.take() {
            plan.select(
                index.as_slice(),
                elements.clone(),
                &budget,
                self.ntuple.key_offset,
            )?;
            remaining.start = end.min(remaining.end);
            if end > remaining.end {
                cache.keep_index(end, index);
            }
        }
        if !remaining.is_empty() {
            for group in self.ntuple.groups_for(remaining.clone()) {
                self.plan_group(group, remaining.clone(), fixed, &mut plan, cache)?;
            }
        }
        let pages = plan.validated(self.previous_pages.bytes)?;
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
        let mut values = PrimitiveColumn::new(&budget, fixed.native.primitive, element_count)?;
        let mut packed = OrderedPages::new(file, self.fetch.as_ref());
        packed.exchange_buffer(&mut cache.packed);
        for (index, &page) in pages.iter().enumerate() {
            if page.is_zero() {
                continue;
            }
            let native = fixed
                .encoding(page.type_code)
                .expect("bound active scalar encoding");
            let first = elements.start.max(page.first);
            let last = elements.end.min(page.end);
            let decoded = packed.read(&pages[index..])?;
            let from = (first - page.first) as usize;
            let to = (last - page.first) as usize;
            native.unpack(
                decoded,
                from..to,
                &mut values,
                (first - elements.start) as usize,
            );
        }
        if last.end > elements.end && !last.is_zero() && last.decoded_size()? <= cache.available() {
            packed.exchange_buffer(&mut cache.packed);
        }
        drop(packed);
        file.check_cancelled("publishing RNTuple batch", self.ntuple.key_offset)?;
        Ok((
            EventBatch::new(self.field.clone(), self.next, values, charge),
            PageTails::fixed(last),
        ))
    }

    fn plan_group(
        &self,
        group: &RNTupleClusterGroup,
        entries: Range<u64>,
        fixed: FixedSelection,
        plan: &mut PagePlan,
        cache: &mut FieldCache,
    ) -> Result<(), Error> {
        let extent = group.page_list;
        let file = self.ntuple.file;
        let bytes = extent.read(file)?;
        let elements = fixed.element_range(entries.clone());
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
            let expected = fixed.element_range(cluster.entries.clone());
            let cluster_pages = cluster
                .pages(
                    &self.ntuple.page_source(),
                    fixed.column,
                    expected.end - expected.start,
                    Some(expected.start),
                )
                .map_err(|error| extent.attribute(error))?;
            if fixed.encoding(cluster_pages.column.type_code).is_none() {
                return Err(extent.error(
                    ErrorKind::Unsupported,
                    "RNTuple active scalar representation is unsupported",
                ));
            }
            if cluster_pages.elements != expected {
                return Err(extent.error(
                    ErrorKind::Malformed,
                    "RNTuple page range differs from its cluster element range",
                ));
            }
            plan.select(
                cluster_pages.pages.as_slice(),
                elements.clone(),
                &file.memory_budget(),
                extent.offset,
            )?;
            if cluster.entries.end > entries.end {
                cache.keep_index(cluster.entries.end, cluster_pages.pages);
            }
        }
        Ok(())
    }
}

pub(super) enum Progress {
    Leaf(PageTails),
    Composite(BudgetArray<Option<ColumnTail>>),
}

/// Only the intersecting locations enter the batch plan. Any longer-lived
/// locations belong to the automatic scan's optional cache.
struct PagePlan {
    storage: Option<BudgetArray<Page>>,
    len: usize,
    max_pages: usize,
}

impl PagePlan {
    fn select(
        &mut self,
        pages: &[Page],
        elements: Range<u64>,
        budget: &MemoryBudget,
        offset: u64,
    ) -> Result<(), Error> {
        let start = pages.partition_point(|page| page.end <= elements.start);
        let end = pages.partition_point(|page| page.first < elements.end);
        let pages = &pages[start..end];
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
