use super::{
    BYTE_COLUMN, CHAR_COLUMN, PageSource, RNTupleEnvelopeExtent, groups_for,
    index::IndexEncoding,
    pages::{Cluster, Page, PageList},
    parallel::OrderedPages,
    read_schema::ByteColumns,
};
use crate::{
    BudgetBuffer, DecodeTransport, Error, ErrorKind, EventBatch, FieldHandle, PreparedDecoder,
    io::ByteSource,
    resources::BudgetArray,
    value::{RecordBuilder, RecordStorage},
};
use std::ops::Range;

#[derive(Clone, Copy, Default)]
pub(super) struct PageTails {
    pub(super) index: Option<Page>,
    pub(super) bytes: Option<Page>,
    cluster: Option<(u64, u64)>, // Entry at cluster start and end of its byte column.
}

impl PageTails {
    pub(super) fn fixed(last: Page) -> Self {
        Self {
            bytes: Some(last),
            ..Self::default()
        }
    }

    fn check(&self, page: Page) -> Result<(), Error> {
        for previous in [self.index, self.bytes].into_iter().flatten() {
            previous.check_overlap(page)?;
        }
        Ok(())
    }
}

pub(super) fn decode<S: ByteSource>(
    source: &PageSource<'_, S>,
    field: &FieldHandle,
    entries: Range<u64>,
    byte_target: usize,
    columns: ByteColumns,
    tails: PageTails,
) -> Result<(EventBatch, PageTails), Error> {
    let charge = EventBatch::reserve_control(&source.file.memory_budget())?;
    let (batch, tails) = read_batch(
        source,
        entries,
        byte_target,
        columns,
        CHAR_COLUMN,
        tails,
        |_| Ok(()),
    )?;
    source
        .file
        .check_cancelled("publishing RNTuple byte strings", source.key_offset)?;
    Ok((
        EventBatch::bytes(
            field.clone(),
            batch.entries.start,
            batch.offsets,
            batch.data,
            charge,
        ),
        tails,
    ))
}

pub(super) fn decode_streamed<S: ByteSource>(
    source: &PageSource<'_, S>,
    field: &FieldHandle,
    entries: Range<u64>,
    byte_target: usize,
    columns: ByteColumns,
    decoder: &PreparedDecoder,
    tails: PageTails,
) -> Result<(EventBatch, PageTails), Error> {
    let budget = source.file.memory_budget();
    let charge = EventBatch::reserve_control(&budget)?;
    let rows = (entries.end - entries.start) as usize;
    let mut storage = RecordStorage::new_field(&budget, field.schema(), field.index, rows)?;
    let (_, tails) = read_batch(
        source,
        entries.clone(),
        byte_target,
        columns,
        BYTE_COLUMN,
        tails,
        |chunk| {
            for (local, bounds) in chunk.offsets.windows(2).enumerate() {
                source
                    .file
                    .check_cancelled("decoding RNTuple streamed field", chunk.extent.offset)?;
                let row = chunk.first_row + local;
                let bytes = &chunk.data[bounds[0]..bounds[1]];
                let mut wire = crate::wire::Wire::new(bytes, 0);
                let mut output = RecordBuilder::for_row(field.schema(), &mut storage, row);
                decoder
                    .run(
                        &mut wire,
                        &mut output.record(field.name())?,
                        Some(source.key_offset),
                    )
                    .and_then(|()| wire.finish())
                    .map_err(|error| {
                        decoder.annotate(
                            chunk.attribute(bounds[0]..bounds[1], error),
                            Some(source.key_offset),
                            "RNTuple streamed field",
                        )
                    })?;
            }
            Ok(())
        },
    )?;
    crate::value::validate(&mut storage)?;
    source
        .file
        .check_cancelled("publishing RNTuple streamed field", source.key_offset)?;
    Ok((
        EventBatch::records(
            field.clone(),
            field.clone(),
            decoder.source_class().clone(),
            entries.start,
            rows,
            storage,
            charge,
        ),
        tails,
    ))
}

/// Inspect the first class body to bind the collection's stored slot class.
pub(super) fn objectwise_clones_selector<S: ByteSource>(
    source: &PageSource<'_, S>,
    columns: ByteColumns,
) -> Result<Option<crate::decoder::clones::Selector>, Error> {
    if source.groups.is_empty() {
        return Ok(None);
    }
    let mut selector = None;
    read_batch(
        source,
        0..1,
        usize::MAX,
        columns,
        BYTE_COLUMN,
        PageTails::default(),
        |chunk| {
            let bounds = chunk.offsets[0]..chunk.offsets[1];
            let wire = crate::wire::Wire::new(&chunk.data[bounds.clone()], 0);
            selector = crate::decoder::clones::selector(
                crate::decoder::clones::NAME,
                &wire,
                &source.file.memory_budget(),
            )
            .and_then(|selector| {
                if selector
                    .as_ref()
                    .is_some_and(|selector| selector.transport() != DecodeTransport::Objectwise)
                {
                    return Err(
                        wire.unsupported("RNTuple TClonesArray requires objectwise slot evidence")
                    );
                }
                Ok(selector)
            })
            .map_err(|error| chunk.attribute(bounds, error))?;
            Ok(())
        },
    )?;
    Ok(selector)
}

fn read_batch<S: ByteSource>(
    source: &PageSource<'_, S>,
    entries: Range<u64>,
    byte_target: usize,
    columns: ByteColumns,
    byte_code: u16,
    mut tails: PageTails,
    mut consume: impl FnMut(ByteChunk<'_>) -> Result<(), Error>,
) -> Result<(ByteBatch, PageTails), Error> {
    let file = source.file;
    let budget = file.memory_budget();
    let count = (entries.end - entries.start) as usize;
    let mut batch = ByteBatch {
        entries: entries.clone(),
        byte_target,
        byte_code,
        columns,
        offsets: BudgetArray::filled(&budget, count + 1, 0usize, source.key_offset)?,
        data: budget.allocate_buffer(0)?,
    };
    for group in groups_for(source.groups, entries.clone()) {
        let extent = group.page_list;
        let wire = extent.read(file)?;
        let mut list = PageList::open(wire.as_slice(), group, source.header)
            .map_err(|e| extent.attribute(e))?;
        while let Some(cluster) = list.next_cluster().map_err(|e| extent.attribute(e))? {
            let first = cluster.entries.start.max(entries.start);
            let end = cluster.entries.end.min(entries.end);
            if first < end {
                batch.append_cluster(
                    source,
                    cluster,
                    first..end,
                    extent,
                    &mut tails,
                    &mut consume,
                )?;
            }
            if end == entries.end {
                break;
            }
        }
    }
    Ok((batch, tails))
}

struct ByteChunk<'a> {
    first_row: usize,
    offsets: &'a [usize],
    data: &'a [u8],
    first_element: u64,
    pages: &'a [Page],
    extent: RNTupleEnvelopeExtent,
}

impl ByteChunk<'_> {
    fn attribute(&self, bytes: Range<usize>, mut error: Error) -> Error {
        if !bytes.is_empty() {
            let relative = error.offset.min((bytes.len() - 1) as u64);
            let element = self.first_element + (bytes.start - self.offsets[0]) as u64 + relative;
            let index = self.pages.partition_point(|page| page.end <= element);
            if let Some(&page) = self.pages.get(index) {
                return page.attribute_byte(element, error);
            }
        }
        // An empty interval has no payload locator.
        error.offset = self.extent.offset;
        error.requested_bytes = self.extent.stored_bytes;
        error
    }
}

struct ByteBatch {
    entries: Range<u64>,
    byte_target: usize,
    byte_code: u16,
    columns: ByteColumns,
    offsets: BudgetArray<usize>,
    data: BudgetBuffer,
}

impl ByteBatch {
    fn append_cluster<S: ByteSource>(
        &mut self,
        source: &PageSource<'_, S>,
        cluster: Cluster<'_>,
        entries: Range<u64>,
        extent: RNTupleEnvelopeExtent,
        tails: &mut PageTails,
        consume: impl FnOnce(ByteChunk<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let bad = |reason| extent.error(ErrorKind::Malformed, reason);
        let resource = || {
            extent.error(
                ErrorKind::ResourceLimit,
                "RNTuple string batch extent exceeds its target",
            )
        };
        let file = source.file;
        let mut index = cluster
            .pages(
                source,
                self.columns.index,
                cluster.entries.end - cluster.entries.start,
                Some(cluster.entries.start),
            )
            .map_err(|e| extent.attribute(e))?;
        if index.elements != cluster.entries {
            return Err(bad(
                "RNTuple string index range differs from cluster entries",
            ));
        }
        let encoding = IndexEncoding::from_code(index.column.type_code).ok_or_else(|| {
            extent.error(
                ErrorKind::Unsupported,
                "RNTuple active string index representation is unsupported",
            )
        })?;
        let index_pages = index.pages.as_slice();
        let &terminal_page = index_pages
            .last()
            .ok_or_else(|| bad("missing RNTuple string offsets"))?;
        tails.check(terminal_page)?;
        let terminal = terminal_page.read(file)?;
        let total = encoding
            .page(terminal_page, terminal.as_slice())
            .terminal()?;
        // Earlier rows need the terminal offset, but can release its page before reading theirs.
        let terminal = (terminal_page.first < entries.end).then_some(terminal);

        let start_row = (entries.start - self.entries.start) as usize;
        let end_row = (entries.end - self.entries.start) as usize;
        let batch_start = self.data.len();
        let start_index = if entries.start == cluster.entries.start {
            entries.start
        } else {
            entries.start - 1
        };
        let offsets_bytes = std::mem::size_of_val(self.offsets.as_slice());
        let slots = &mut self.offsets.as_mut_slice()[start_row..=end_row];
        debug_assert_eq!(slots[0], batch_start);
        let starts_cluster = start_index == entries.start;
        let mut lower = starts_cluster.then_some(0);
        let mut previous = 0;
        let mut seen = 0;
        let mut last_index = terminal_page;
        let first_page = index_pages.partition_point(|page| page.end <= start_index);
        for &page in &index_pages[first_page..] {
            if page.first >= entries.end {
                break;
            }
            tails.check(page)?;
            // The terminal page is also used to obtain the complete cluster byte extent.
            let loaded;
            let wire = if page.first == terminal_page.first {
                terminal.as_ref().unwrap().as_slice()
            } else {
                loaded = page.read(file)?;
                loaded.as_slice()
            };
            let span = start_index.max(page.first)..entries.end.min(page.end);
            encoding.page(page, wire).visit(span, |end| {
                if end < previous || end > total {
                    return Err(bad(
                        "RNTuple string offsets are decreasing or outside the byte column",
                    ));
                }
                previous = end;
                if let Some(lower) = lower {
                    seen += 1;
                    slots[seen] = usize::try_from(end - lower)
                        .ok()
                        .and_then(|len| batch_start.checked_add(len))
                        .ok_or_else(resource)?;
                } else {
                    lower = Some(end);
                }
                Ok(())
            })?;
            last_index = page;
        }
        drop(terminal);
        if seen != end_row - start_row {
            return Err(bad("RNTuple string offsets do not cover requested entries"));
        }
        let used = slots[seen];
        if self.entries.end - self.entries.start > 1
            && used.saturating_add(offsets_bytes) > self.byte_target
        {
            return Err(resource());
        }
        let mut data = cluster
            .pages(source, self.columns.bytes, total, None)
            .map_err(|e| extent.attribute(e))?;
        if data.column.type_code != self.byte_code {
            return Err(extent.error(
                ErrorKind::Unsupported,
                "RNTuple active byte column representation is unsupported",
            ));
        }
        index.validate_with(&mut data)?;
        let base = data.elements.start;
        if (cluster.entries.start == 0 && base != 0)
            || tails
                .cluster
                .is_some_and(|(start, end)| start != cluster.entries.start && end != base)
        {
            return Err(bad(
                "RNTuple string byte ranges do not continue across clusters",
            ));
        }
        let selected = base + lower.expect("at least one admitted offset")..base + previous;
        self.data.resize(used)?;
        let pages = data.pages.as_slice();
        if !selected.is_empty() {
            let first_page = pages.partition_point(|page| page.end <= selected.start);
            let end_page = pages.partition_point(|page| page.first < selected.end);
            let selected_pages = &pages[first_page..end_page];
            // Admit only the prefix that agrees with the incoming tails. A
            // checksum or I/O error in that prefix still takes precedence.
            let conflict = selected_pages
                .iter()
                .enumerate()
                .find_map(|(index, &page)| tails.check(page).err().map(|error| (index, error)));
            let admitted = &selected_pages[..conflict
                .as_ref()
                .map_or(selected_pages.len(), |(index, _)| *index)];
            let mut packed = OrderedPages::new(file, source.fetch);
            for (index, &page) in admitted.iter().enumerate() {
                let start = page.first.max(selected.start);
                let end = page.end.min(selected.end);
                let wire = packed.read(&admitted[index..])?;
                let output = batch_start + (start - selected.start) as usize
                    ..batch_start + (end - selected.start) as usize;
                self.data.as_mut_slice()[output].copy_from_slice(
                    &wire[(start - page.first) as usize..(end - page.first) as usize],
                );
                tails.bytes = Some(page);
            }
            if let Some((_, error)) = conflict {
                return Err(error);
            }
        }
        tails.index = Some(last_index);
        tails.cluster = Some((cluster.entries.start, data.elements.end));
        consume(ByteChunk {
            first_row: start_row,
            offsets: slots,
            data: self.data.as_slice(),
            first_element: selected.start,
            pages,
            extent,
        })
    }
}
