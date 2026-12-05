use super::{
    RNTuple, RNTupleClusterGroup, RNTupleColumnId, RNTuplePhysicalColumn,
    layout::Header,
    native::packed_bytes,
    wire::{self, Wire},
};
use crate::{BudgetBuffer, Error, ErrorKind, RootFile, io::ByteSource, resources::BudgetArray};
use std::ops::Range;
use xxhash_rust::xxh3::xxh3_64;

pub(super) struct PageList<'a> {
    summaries: Wire<'a>,
    locations: Wire<'a>,
    clusters: usize,
    columns: usize,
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
            columns: header.columns.as_slice().len(),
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
        if count != self.columns {
            return Err(columns.bad("RNTuple cluster column count differs from its header"));
        }
        self.next_entry = end;
        self.clusters -= 1;
        Ok(Some(Cluster {
            entries: first..end,
            columns,
        }))
    }
}

pub(super) struct Cluster<'a> {
    pub(super) entries: Range<u64>,
    columns: Wire<'a>,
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
            for _ in 0..list.columns {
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
        ntuple: &RNTuple<'_, S>,
        column: RNTuplePhysicalColumn,
    ) -> Result<RNTuplePhysicalColumn, Error> {
        let header = &ntuple.header;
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
        for representation in set.representations() {
            ntuple
                .file
                .check_cancelled("selecting RNTuple column representation", frames.offset())?;
            let mut active_count = 0;
            for &id in representation {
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
        ntuple: &RNTuple<'_, S>,
        column: RNTuplePhysicalColumn,
        expected_count: u64,
    ) -> Result<ColumnPages, Error> {
        let column = self.active_column(ntuple, column)?;
        let (mut wire, count) = self.column_frame(column.id)?;
        if count as u64 > expected_count {
            return Err(wire.bad("RNTuple page count exceeds its cluster column elements"));
        }
        let mut pages = BudgetArray::filled(
            &ntuple.file.memory_budget(),
            count,
            Page::default(),
            wire.offset(),
        )?;
        let mut first = 0;
        for page in pages.as_mut_slice() {
            ntuple
                .file
                .check_cancelled("parsing RNTuple page locations", wire.offset())?;
            *page = Page::parse(&mut wire, ntuple, column, first, expected_count)?;
            first = page.end;
        }
        let first_element = wire.u64()? as i64;
        if first_element < 0 {
            return Err(wire.bad("RNTuple active column is suppressed"));
        }
        wire.u32()?; // Compression settings. ROOT block headers identify actual codecs.
        if first != expected_count {
            return Err(wire.bad("RNTuple page range differs from its cluster element range"));
        }
        let offset = first_element as u64;
        let end = offset
            .checked_add(first)
            .ok_or_else(|| wire.bad("RNTuple column element range overflow"))?;
        for page in pages.as_mut_slice() {
            page.first += offset;
            page.end += offset;
        }
        Page::validate_extents(pages.as_mut_slice())?;
        Ok(ColumnPages {
            column,
            elements: offset..end,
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
        left.sort_unstable_by_key(|page| page.offset);
        right.sort_unstable_by_key(|page| page.offset);
        let mut left_iter = left.iter().copied().peekable();
        let mut previous: Option<Page> = None;
        for page in right.iter().copied() {
            while left_iter
                .peek()
                .is_some_and(|next| next.offset <= page.offset)
            {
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
    offset: u64,
    stored: u32,
    checksummed: bool,
}

impl Page {
    pub(super) fn malformed(self, context: &'static str) -> Error {
        Error::new(
            ErrorKind::Malformed,
            context,
            self.offset,
            self.sealed_bytes(),
        )
    }
    pub(super) fn validate_extents(pages: &mut [Self]) -> Result<(), Error> {
        pages.sort_unstable_by_key(|page| page.offset);
        for pair in pages.windows(2) {
            pair[0].check_overlap(pair[1])?;
        }
        pages.sort_unstable_by_key(|page| page.first);
        Ok(())
    }

    pub(super) fn check_overlap(self, other: Self) -> Result<(), Error> {
        if self.offset < other.byte_end()
            && other.offset < self.byte_end()
            && (self.offset != other.offset || self.byte_end() != other.byte_end())
        {
            return Err(Error::new(
                ErrorKind::Malformed,
                "partially overlapping RNTuple page locators",
                other.offset,
                other.sealed_bytes(),
            ));
        }
        Ok(())
    }

    fn sealed_bytes(self) -> u64 {
        u64::from(self.stored) + if self.checksummed { 8 } else { 0 }
    }

    fn byte_end(self) -> u64 {
        self.offset + self.sealed_bytes()
    }

    fn parse<S: ByteSource>(
        wire: &mut Wire<'_>,
        ntuple: &RNTuple<'_, S>,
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
        let page = Self {
            first,
            end,
            type_code: column.type_code,
            offset,
            stored,
            checksummed: elements < 0,
        };
        let file = ntuple.file;
        if stored == 0
            || u64::from(stored) > packed_bytes(column.bits_on_storage, count)
            || offset < file.source_begin()
            || page.sealed_bytes() > file.source_end().saturating_sub(offset)
        {
            return Err(wire.bad("invalid RNTuple sealed page extent"));
        }
        if ntuple.anchor.max_key_size() != 0 && page.sealed_bytes() > ntuple.anchor.max_key_size() {
            return Err(wire.unsupported("RNTuple sealed page spans multiple blobs"));
        }
        let span = page.offset..page.byte_end();
        let page_lists = ntuple.page_lists.as_slice();
        let next = page_lists.partition_point(|extent| extent.end() <= span.start);
        if ntuple.anchor.overlaps_metadata(&span)
            || page_lists
                .get(next)
                .is_some_and(|extent| extent.overlaps_range(&span))
        {
            return Err(wire.bad("RNTuple page overlaps dataset metadata"));
        }
        Ok(page)
    }

    pub(super) fn read<S: ByteSource>(
        self,
        file: &RootFile<S>,
        bits: u16,
    ) -> Result<BudgetBuffer, Error> {
        let budget = file.memory_budget();
        let decoded = usize::try_from(packed_bytes(bits, self.end - self.first)).map_err(|_| {
            Error::new(
                ErrorKind::ResourceLimit,
                "decoded RNTuple page size",
                self.offset,
                self.sealed_bytes(),
            )
        })?;
        let mut stored = budget.allocate_at(self.stored as usize, "RNTuple page", self.offset)?;
        file.read_at(self.offset, stored.as_mut_slice(), "RNTuple page")?;
        if self.checksummed {
            let mut checksum = [0; 8];
            file.read_at(
                self.offset + u64::from(self.stored),
                &mut checksum,
                "RNTuple page checksum",
            )?;
            if xxh3_64(stored.as_slice()) != u64::from_le_bytes(checksum) {
                return Err(self.malformed("RNTuple sealed page checksum mismatch"));
            }
        }
        crate::compression::expand(
            stored,
            0,
            decoded,
            &budget,
            self.offset,
            file.cancellation(),
        )
    }
}
