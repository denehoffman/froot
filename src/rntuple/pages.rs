use super::{
    RNTuple, RNTupleClusterGroup,
    layout::Header,
    native::Native,
    read_schema::Selection,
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
    pub(super) fn pages<S: ByteSource>(
        mut self,
        ntuple: &RNTuple<'_, S>,
        selection: Selection,
    ) -> Result<BudgetArray<Page>, Error> {
        for _ in 0..selection.column.id.index() {
            self.columns.list(4)?;
        }
        let (mut wire, count) = self.columns.list(8)?;
        let elements = selection.element_range(self.entries);
        if count as u64 > elements.end - elements.start {
            return Err(wire.bad("RNTuple page count exceeds its cluster column elements"));
        }
        let mut pages = BudgetArray::filled(
            &ntuple.file.memory_budget(),
            count,
            Page::default(),
            wire.offset(),
        )?;
        let mut first = elements.start;
        for page in pages.as_mut_slice() {
            ntuple
                .file
                .check_cancelled("parsing RNTuple page locations", wire.offset())?;
            *page = Page::parse(&mut wire, ntuple, selection.native, first, elements.end)?;
            first = page.end;
        }
        let first_element = wire.u64()? as i64;
        if first_element < 0 {
            return Err(wire.unsupported("RNTuple selected column is suppressed"));
        }
        wire.u32()?; // Compression settings. ROOT block headers identify actual codecs.
        if first != elements.end || first_element as u64 != elements.start {
            return Err(wire.bad("RNTuple page range differs from its cluster element range"));
        }
        Page::validate_extents(pages.as_mut_slice())?;
        Ok(pages)
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Page {
    pub(super) first: u64,
    pub(super) end: u64,
    offset: u64,
    stored: u32,
    checksummed: bool,
}

impl Page {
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
        native: Native,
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
            offset,
            stored,
            checksummed: elements < 0,
        };
        let file = ntuple.file;
        if stored == 0
            || u64::from(stored) > native.packed_bytes(count)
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
        native: Native,
    ) -> Result<BudgetBuffer, Error> {
        let budget = file.memory_budget();
        let decoded =
            usize::try_from(native.packed_bytes(self.end - self.first)).map_err(|_| {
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
                return Err(Error::new(
                    ErrorKind::Malformed,
                    "RNTuple sealed page checksum mismatch",
                    self.offset,
                    self.sealed_bytes(),
                ));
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
