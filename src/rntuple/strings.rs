use super::{
    CHAR_COLUMN, RNTuple, RNTupleEnvelopeExtent,
    index::IndexEncoding,
    pages::{Cluster, Page, PageList},
    read_schema::StringColumns,
};
use crate::{
    BudgetBuffer, Error, ErrorKind, EventBatch, FieldHandle, io::ByteSource, resources::BudgetArray,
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
    ntuple: &RNTuple<'_, S>,
    field: &FieldHandle,
    entries: Range<u64>,
    byte_target: usize,
    columns: StringColumns,
    mut tails: PageTails,
) -> Result<(EventBatch, PageTails), Error> {
    let file = ntuple.file;
    let budget = file.memory_budget();
    let charge = EventBatch::reserve_control(&budget)?;
    let count = (entries.end - entries.start) as usize;
    let mut batch = ByteBatch {
        entries: entries.clone(),
        byte_target,
        offsets: BudgetArray::filled(&budget, count + 1, 0usize, ntuple.key_offset)?,
        data: budget.allocate_buffer(0)?,
    };
    for group in ntuple.groups_for(entries.clone()) {
        let extent = group.page_list;
        let wire = extent.read(file)?;
        let mut list = PageList::open(wire.as_slice(), group, &ntuple.header)
            .map_err(|e| extent.attribute(e))?;
        while let Some(cluster) = list.next_cluster().map_err(|e| extent.attribute(e))? {
            let first = cluster.entries.start.max(entries.start);
            let end = cluster.entries.end.min(entries.end);
            if first < end {
                batch.append_cluster(ntuple, cluster, first..end, columns, extent, &mut tails)?;
            }
            if end == entries.end {
                break;
            }
        }
    }
    file.check_cancelled("publishing RNTuple byte strings", ntuple.key_offset)?;
    Ok((
        EventBatch::bytes(
            field.clone(),
            entries.start,
            batch.offsets,
            batch.data,
            charge,
        ),
        tails,
    ))
}

struct ByteBatch {
    entries: Range<u64>,
    byte_target: usize,
    offsets: BudgetArray<usize>,
    data: BudgetBuffer,
}

impl ByteBatch {
    fn append_cluster<S: ByteSource>(
        &mut self,
        ntuple: &RNTuple<'_, S>,
        cluster: Cluster<'_>,
        entries: Range<u64>,
        columns: StringColumns,
        extent: RNTupleEnvelopeExtent,
        tails: &mut PageTails,
    ) -> Result<(), Error> {
        let bad = |reason| extent.error(ErrorKind::Malformed, reason);
        let resource = || {
            extent.error(
                ErrorKind::ResourceLimit,
                "RNTuple string batch extent exceeds its target",
            )
        };
        let file = ntuple.file;
        let mut index = cluster
            .pages(
                ntuple,
                columns.index,
                cluster.entries.end - cluster.entries.start,
                Some(cluster.entries.start),
            )
            .map_err(|e| extent.attribute(e))?;
        if index.elements != cluster.entries {
            return Err(bad(
                "RNTuple string index range differs from cluster entries",
            ));
        }
        let bits = index.column.bits_on_storage;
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
        let terminal = terminal_page.read(file, bits)?;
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
                loaded = page.read(file, bits)?;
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
            && used.saturating_add(std::mem::size_of_val(self.offsets.as_slice()))
                > self.byte_target
        {
            return Err(resource());
        }
        let mut data = cluster
            .pages(ntuple, columns.bytes, total, None)
            .map_err(|e| extent.attribute(e))?;
        if data.column.type_code != CHAR_COLUMN {
            return Err(extent.error(
                ErrorKind::Unsupported,
                "RNTuple active string byte representation is unsupported",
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
            for &page in &pages[first_page..] {
                let start = page.first.max(selected.start);
                let end = page.end.min(selected.end);
                if start >= end {
                    break;
                }
                tails.check(page)?;
                let wire = page.read(file, data.column.bits_on_storage)?;
                let output = batch_start + (start - selected.start) as usize
                    ..batch_start + (end - selected.start) as usize;
                self.data.as_mut_slice()[output].copy_from_slice(
                    &wire.as_slice()[(start - page.first) as usize..(end - page.first) as usize],
                );
                tails.bytes = Some(page);
            }
        }
        tails.index = Some(last_index);
        tails.cluster = Some((cluster.entries.start, data.elements.end));
        Ok(())
    }
}
