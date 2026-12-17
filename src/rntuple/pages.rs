use super::{
    PageSource, RNTupleClusterGroup, RNTupleColumnId, RNTuplePhysicalColumn,
    layout::Header,
    native::packed_bytes,
    wire::{self, Wire},
};
use crate::{
    BudgetBuffer, Error, ErrorKind, MemoryBudget, RootFile, io::ByteSource, resources::BudgetArray,
};
use std::{num::NonZeroU32, ops::Range};
use xxhash_rust::xxh3::xxh3_64;

pub(super) struct PageList<'a> {
    summaries: Wire<'a>,
    locations: Wire<'a>,
    clusters: usize,
    columns: Range<usize>,
    next_entry: u64,
    end: u64,
}

impl<'a> PageList<'a> {
    pub(super) fn open(
        bytes: &'a [u8],
        group: &RNTupleClusterGroup,
        header: &Header,
    ) -> Result<Self, Error> {
        let (mut wire, _) = Wire::envelope(bytes, group.page_list, wire::PAGE_LIST)?;
        wire.associate(header.checksum)?;
        let (summaries, count) = wire.list(24)?;
        if count != group.clusters as usize {
            return Err(summaries.bad("RNTuple cluster summary count differs from its group"));
        }
        let (locations, clusters) = wire.list(12)?;
        if clusters != count {
            return Err(locations.bad("RNTuple cluster location count differs from its group"));
        }
        Ok(Self {
            summaries,
            locations,
            clusters,
            columns: header.header_columns..header.columns.as_slice().len(),
            next_entry: group.first_entry,
            end: group.first_entry + group.entry_span,
        })
    }

    pub(super) fn next_cluster(&mut self) -> Result<Option<Cluster<'a>>, Error> {
        if self.clusters == 0 {
            return Ok(None);
        }
        let mut summary = self.summaries.record()?;
        let first = summary.u64()?;
        let word = summary.u64()?;
        if word & (1 << 56) != 0 {
            return Err(summary.unsupported("RNTuple sharded clusters are unsupported"));
        }
        let size = word & ((1 << 56) - 1);
        if first != self.next_entry || size == 0 {
            return Err(summary.bad("inconsistent RNTuple cluster entry range"));
        }
        let end = first
            .checked_add(size)
            .filter(|&end| end <= self.end && (self.clusters != 1 || end == self.end))
            .ok_or_else(|| summary.bad("RNTuple cluster entry ranges differ from their group"))?;
        let (columns, count) = self.locations.list(12)?;
        if count < self.columns.start || count > self.columns.end {
            return Err(columns.bad("RNTuple cluster column count differs from its header"));
        }
        self.next_entry = end;
        self.clusters -= 1;
        Ok(Some(Cluster {
            entries: first..end,
            columns,
            count,
        }))
    }
}

pub(super) struct Cluster<'a> {
    pub(super) entries: Range<u64>,
    columns: Wire<'a>,
    count: usize,
}

pub(super) fn validate_page_list<S: ByteSource>(
    file: &RootFile<S>,
    group: &RNTupleClusterGroup,
    header: &Header,
) -> Result<(), Error> {
    let extent = group.page_list;
    let bytes = extent.read(file)?;
    let validate = || {
        let mut list = PageList::open(bytes.as_slice(), group, header)?;
        while let Some(mut cluster) = list.next_cluster()? {
            file.check_cancelled(
                "parsing RNTuple cluster locations",
                cluster.columns.offset(),
            )?;
            for _ in 0..cluster.count {
                let (pages, _) = cluster.columns.list(4)?;
                if pages.remaining() < 8 {
                    return Err(pages.bad("RNTuple page range is missing its element offset"));
                }
            }
        }
        Ok(())
    };
    validate().map_err(|error| extent.attribute(error))
}

impl Cluster<'_> {
    fn column_frame(&self, id: RNTupleColumnId) -> Result<(Wire<'_>, usize), Error> {
        let mut columns = self.columns.clone();
        for _ in 0..id.index() {
            columns.list(4)?;
        }
        columns.list(8)
    }

    fn active_column<S: ByteSource>(
        &self,
        source: &PageSource<'_, S>,
        column: RNTuplePhysicalColumn,
    ) -> Result<RNTuplePhysicalColumn, Error> {
        let header = source.header;
        let Some(routes) = &header.routes else {
            return Ok(column);
        };
        let set = routes.field(column.field);
        if set.representations().len() <= 1 {
            return Ok(column);
        }
        let lane = set
            .ids
            .iter()
            .position(|&id| id == column.id.index() as usize)
            .expect("bound physical column")
            % set.width;
        let mut active = None;
        let mut frames = self.columns.clone();
        let mut next = 0;
        for (ordinal, representation) in set.representations().enumerate() {
            source
                .file
                .check_cancelled("selecting RNTuple column representation", frames.offset())?;
            // Pre-extension clusters omit new physical columns altogether.
            // Only the first representation can provide the synthetic values
            // of a field whose entire column set is still absent.
            if representation[0] >= self.count {
                if ordinal == 0
                    && header
                        .footer_first(representation[0])
                        .is_some_and(|first| first >= 0)
                {
                    active = Some(representation[lane]);
                }
                break;
            }
            let mut active_count = 0;
            for &id in representation {
                if id >= self.count {
                    break;
                }
                for _ in next..id {
                    frames.list(4)?;
                }
                let (mut frame, pages) = frames.list(8)?;
                next = id + 1;
                if pages != 0 {
                    // A nonempty page list participates as an active lane. The
                    // selected frame's locator and element offset are checked below.
                    active_count += 1;
                } else if (frame.u64()? as i64) >= 0 {
                    frame.u32()?;
                    active_count += 1;
                } else if frame.remaining() != 0 {
                    return Err(frame.bad("RNTuple suppressed column carries unexpected data"));
                }
            }
            if active_count == 0 {
                continue;
            }
            if active_count != set.width {
                return Err(self
                    .columns
                    .bad("RNTuple representation has partially suppressed columns"));
            }
            if active.replace(representation[lane]).is_some() {
                return Err(self
                    .columns
                    .bad("RNTuple field has multiple active representations"));
            }
        }
        active
            .map(|id| header.columns.as_slice()[id])
            .ok_or_else(|| {
                self.columns
                    .bad("RNTuple field has no active representation")
            })
    }

    pub(super) fn pages<S: ByteSource>(
        &self,
        source: &PageSource<'_, S>,
        column: RNTuplePhysicalColumn,
        expected_count: u64,
        expected_start: Option<u64>,
    ) -> Result<ColumnPages, Error> {
        let column = self.active_column(source, column)?;
        let id = column.id.index() as usize;
        let first = source.header.footer_first(id).unwrap_or(0);
        let mut prefix = 0;
        if first > 0 {
            let start = expected_start.ok_or_else(|| {
                self.columns
                    .unsupported("RNTuple deferred column has no entry-based coordinates")
            })?;
            prefix = (first as u64).saturating_sub(start).min(expected_count);
        }
        let real_count = expected_count - prefix;
        if id >= self.count {
            if real_count != 0 || first < 0 {
                return Err(self
                    .columns
                    .bad("RNTuple cluster is missing a stored column range"));
            }
            let start = expected_start.unwrap_or(0);
            let end = start
                .checked_add(expected_count)
                .ok_or_else(|| self.columns.bad("RNTuple column element range overflow"))?;
            let mut pages = BudgetArray::filled(
                &source.file.memory_budget(),
                usize::from(prefix != 0),
                Page::default(),
                self.columns.offset(),
            )?;
            if let Some(page) = pages.as_mut_slice().first_mut() {
                *page = Page::zero(start..end, column.type_code);
            }
            return Ok(ColumnPages {
                column,
                elements: start..end,
                pages,
            });
        }
        let (mut wire, count) = self.column_frame(column.id)?;
        if count as u64 > real_count {
            return Err(wire.bad("RNTuple page count exceeds its cluster column elements"));
        }
        let mut pages = BudgetArray::filled(
            &source.file.memory_budget(),
            count + usize::from(prefix != 0),
            Page::default(),
            wire.offset(),
        )?;
        let (zero_page, stored_pages) = pages.as_mut_slice().split_at_mut(usize::from(prefix != 0));
        let mut length = 0;
        for page in &mut *stored_pages {
            source
                .file
                .check_cancelled("parsing RNTuple page locations", wire.offset())?;
            *page = Page::parse(&mut wire, source, column, length, real_count)?;
            length = page.end;
        }
        let offset = wire.u64()? as i64;
        if offset < 0 {
            return Err(wire.bad("RNTuple active column is suppressed"));
        }
        wire.u32()?; // Compression settings. ROOT block headers identify actual codecs.
        let offset = offset as u64;
        if length != real_count {
            return Err(wire.bad("RNTuple page range differs from its cluster element range"));
        }
        if first < 0 && offset < first.unsigned_abs() {
            return Err(wire.bad("RNTuple deferred suppressed column has an early active range"));
        }
        let start = offset.checked_sub(prefix).ok_or_else(|| {
            wire.bad("RNTuple deferred column starts before its synthetic prefix")
        })?;
        if first > 0 && expected_start.is_some_and(|expected| start != expected) {
            return Err(wire.bad("RNTuple page range differs from its cluster element range"));
        }
        let end = offset
            .checked_add(length)
            .ok_or_else(|| wire.bad("RNTuple column element range overflow"))?;
        if let Some(page) = zero_page.first_mut() {
            *page = Page::zero(start..offset, column.type_code);
        }
        for page in &mut *stored_pages {
            page.first += offset;
            page.end += offset;
        }
        Page::validate_extents(stored_pages)?;
        Ok(ColumnPages {
            column,
            elements: start..end,
            pages,
        })
    }
}

pub(super) struct ColumnPages {
    pub(super) column: RNTuplePhysicalColumn,
    pub(super) elements: Range<u64>,
    pub(super) pages: BudgetArray<Page>,
}

impl ColumnPages {
    pub(super) fn validate_with(&mut self, other: &mut Self) -> Result<(), Error> {
        let left = self.pages.as_mut_slice();
        let right = other.pages.as_mut_slice();
        left.sort_unstable_by_key(|page| page.location.map(|location| location.offset));
        right.sort_unstable_by_key(|page| page.location.map(|location| location.offset));
        let mut left_iter = left.iter().copied().peekable();
        let mut previous: Option<Page> = None;
        for page in right.iter().copied() {
            while left_iter.peek().is_some_and(|next| {
                next.location.map(|location| location.offset)
                    <= page.location.map(|location| location.offset)
            }) {
                let next = left_iter.next().unwrap();
                if let Some(previous) = previous {
                    previous.check_overlap(next)?;
                }
                previous = Some(next);
            }
            if let Some(previous) = previous {
                previous.check_overlap(page)?;
            }
            previous = Some(page);
        }
        if let (Some(previous), Some(next)) = (previous, left_iter.next()) {
            previous.check_overlap(next)?;
        }
        left.sort_unstable_by_key(|page| page.first);
        right.sort_unstable_by_key(|page| page.first);
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Page {
    pub(super) first: u64,
    pub(super) end: u64,
    pub(super) type_code: u16,
    bits: u16,
    location: Option<PageLocation>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PageLocation {
    offset: u64,
    stored: NonZeroU32,
    checksummed: bool,
}

impl PageLocation {
    fn sealed_bytes(self) -> u64 {
        u64::from(self.stored.get()) + if self.checksummed { 8 } else { 0 }
    }

    fn byte_end(self) -> u64 {
        self.offset + self.sealed_bytes()
    }
}

impl Page {
    fn zero(elements: Range<u64>, type_code: u16) -> Self {
        Self {
            first: elements.start,
            end: elements.end,
            type_code,
            bits: 0,
            location: None,
        }
    }

    pub(super) fn is_zero(self) -> bool {
        self.location.is_none()
    }

    pub(super) fn malformed(self, context: &'static str) -> Error {
        let location = self
            .location
            .expect("only stored RNTuple pages can be malformed");
        Error::new(
            ErrorKind::Malformed,
            context,
            location.offset,
            location.sealed_bytes(),
        )
    }

    pub(super) fn attribute_byte(self, element: u64, mut error: Error) -> Error {
        let Some(location) = self.location else {
            return error;
        };
        if u64::from(location.stored.get()) == self.end - self.first {
            error.offset = location.offset + (element - self.first);
        } else {
            error.offset = location.offset;
            error.requested_bytes = location.sealed_bytes();
        }
        error
    }

    pub(super) fn validate_extents(pages: &mut [Self]) -> Result<(), Error> {
        pages.sort_unstable_by_key(|page| page.location.map(|location| location.offset));
        for pair in pages.windows(2) {
            pair[0].check_overlap(pair[1])?;
        }
        pages.sort_unstable_by_key(|page| page.first);
        Ok(())
    }

    pub(super) fn check_overlap(self, other: Self) -> Result<(), Error> {
        let (Some(left), Some(right)) = (self.location, other.location) else {
            return Ok(());
        };
        if left.offset < right.byte_end() && right.offset < left.byte_end() {
            if left.offset != right.offset || left.byte_end() != right.byte_end() {
                return Err(other.malformed("partially overlapping RNTuple page locators"));
            }
            if !self.shares_storage(other) {
                return Err(other.malformed("incompatible RNTuple page locators share an extent"));
            }
        }
        Ok(())
    }

    pub(super) fn shares_storage(self, other: Self) -> bool {
        self.location.is_some()
            && self.location == other.location
            && self.packed_len() == other.packed_len()
    }

    fn packed_len(self) -> u64 {
        packed_bytes(self.bits, self.end - self.first)
    }

    fn parse<S: ByteSource>(
        wire: &mut Wire<'_>,
        source: &PageSource<'_, S>,
        column: RNTuplePhysicalColumn,
        first: u64,
        cluster_end: u64,
    ) -> Result<Self, Error> {
        let elements = wire.u32()? as i32;
        let count = elements
            .checked_abs()
            .filter(|&count| count != 0)
            .ok_or_else(|| wire.bad("invalid RNTuple page element count"))?
            as u64;
        let end = first
            .checked_add(count)
            .filter(|&end| end <= cluster_end)
            .ok_or_else(|| wire.bad("RNTuple page elements exceed its cluster"))?;
        let stored = wire.u32()?;
        if (stored as i32) < 0 {
            return Err(wire.unsupported("extended RNTuple page locator is unsupported"));
        }
        let offset = wire.u64()?;
        let stored = NonZeroU32::new(stored)
            .ok_or_else(|| wire.bad("invalid RNTuple sealed page extent"))?;
        let location = PageLocation {
            offset,
            stored,
            checksummed: elements < 0,
        };
        let file = source.file;
        if u64::from(stored.get()) > packed_bytes(column.bits_on_storage, count)
            || offset < file.source_begin()
            || location.sealed_bytes() > file.source_end().saturating_sub(offset)
        {
            return Err(wire.bad("invalid RNTuple sealed page extent"));
        }
        if source.anchor.max_key_size() != 0
            && location.sealed_bytes() > source.anchor.max_key_size()
        {
            return Err(wire.unsupported("RNTuple sealed page spans multiple blobs"));
        }
        let span = offset..location.byte_end();
        let metadata_extents = source.metadata_extents;
        let next = metadata_extents.partition_point(|extent| extent.end() <= span.start);
        if source.anchor.overlaps_metadata(&span)
            || metadata_extents
                .get(next)
                .is_some_and(|extent| extent.overlaps_range(&span))
        {
            return Err(wire.bad("RNTuple page overlaps dataset metadata"));
        }
        Ok(Self {
            first,
            end,
            type_code: column.type_code,
            bits: column.bits_on_storage,
            location: Some(location),
        })
    }

    pub(super) fn read<S: ByteSource>(self, file: &RootFile<S>) -> Result<BudgetBuffer, Error> {
        let budget = file.memory_budget();
        let Some((offset, size)) = self.stored_extent() else {
            return budget.allocate_buffer(0);
        };
        let decoded = self.decoded_size()?;
        let mut stored = budget.allocate_at(size, "RNTuple page", offset)?;
        self.read_stored(stored.as_mut_slice(), |offset, buffer, context| {
            file.read_at(offset, buffer, context)
        })?;
        let expanded = self.expand(file, &stored, decoded)?;
        Ok(expanded.unwrap_or(stored))
    }

    pub(super) fn stored_extent(self) -> Option<(u64, usize)> {
        self.location
            .map(|location| (location.offset, location.stored.get() as usize))
    }

    pub(super) fn read_stored(
        self,
        stored: &mut [u8],
        mut read: impl FnMut(u64, &mut [u8], &'static str) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let location = self.location.expect("stored RNTuple page");
        read(location.offset, stored, "RNTuple page")?;
        if location.checksummed {
            let mut checksum = [0; 8];
            read(
                location.offset + u64::from(location.stored.get()),
                &mut checksum,
                "RNTuple page checksum",
            )?;
            if xxh3_64(stored) != u64::from_le_bytes(checksum) {
                return Err(self.malformed("RNTuple sealed page checksum mismatch"));
            }
        }
        Ok(())
    }

    pub(super) fn decoded_size(self) -> Result<usize, Error> {
        let location = self.location.expect("stored RNTuple page");
        usize::try_from(self.packed_len()).map_err(|_| {
            Error::new(
                ErrorKind::ResourceLimit,
                "decoded RNTuple page size",
                location.offset,
                location.sealed_bytes(),
            )
        })
    }

    pub(super) fn expand<S: ByteSource>(
        self,
        file: &RootFile<S>,
        stored: &BudgetBuffer,
        decoded: usize,
    ) -> Result<Option<BudgetBuffer>, Error> {
        let location = self.location.expect("stored RNTuple page");
        crate::compression::expand_rntuple(
            stored,
            decoded,
            &file.memory_budget(),
            location.offset,
            file.cancellation(),
        )
    }
}

/// One reusable packed page for the current read, charged to the file owner.
/// Logical column encodings and element positions are applied by each caller.
#[derive(Default)]
pub(super) struct PageBuffer(Option<(Page, BudgetBuffer)>);

impl PageBuffer {
    pub(super) fn is_loaded(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn read<S: ByteSource>(
        &mut self,
        file: &RootFile<S>,
        page: Page,
    ) -> Result<&[u8], Error> {
        self.read_with(page, || page.read(file))
    }

    pub(super) fn read_with(
        &mut self,
        page: Page,
        load: impl FnOnce() -> Result<BudgetBuffer, Error>,
    ) -> Result<&[u8], Error> {
        if page.is_zero() {
            return Ok(&[]);
        }
        if !self
            .0
            .as_ref()
            .is_some_and(|(saved, _)| saved.shares_storage(page))
        {
            self.0 = None;
            self.0 = Some((page, load()?));
        }
        Ok(self.0.as_ref().unwrap().1.as_slice())
    }
}

/// Keep locator metadata for the selected columns of a composite projection.
#[derive(Default)]
pub(super) struct PageRanges {
    small: [Page; 4],
    extra: Option<BudgetArray<Page>>,
    len: usize,
}

impl PageRanges {
    pub(super) fn observe(&mut self, page: Page, budget: &MemoryBudget) -> Result<(), Error> {
        let Some(location) = page.location else {
            return Ok(());
        };
        let slots = self
            .extra
            .as_ref()
            .map_or(&self.small[..], BudgetArray::as_slice);
        if slots[..self.len]
            .last()
            .is_some_and(|last| last.shares_storage(page))
        {
            return Ok(());
        }
        if self.len == slots.len() {
            let mut replacement = BudgetArray::filled(
                budget,
                slots.len().saturating_mul(2),
                Page::default(),
                location.offset,
            )?;
            replacement.as_mut_slice()[..self.len].copy_from_slice(slots);
            self.extra = Some(replacement);
        }
        let slots = self
            .extra
            .as_mut()
            .map_or(&mut self.small[..], BudgetArray::as_mut_slice);
        slots[self.len] = page;
        self.len += 1;
        Ok(())
    }

    pub(super) fn validate(&mut self) -> Result<(), Error> {
        let slots = self
            .extra
            .as_mut()
            .map_or(&mut self.small[..], BudgetArray::as_mut_slice);
        Page::validate_extents(&mut slots[..self.len])
    }
}
