//! TBasket objects inside TBranch::fBaskets. The offset table precedes the
//! original basket buffer, whose offsets include a second (stale) key header.
//! Keep only checked locations here. The tree already owns the full buffer.
use super::*;
use crate::compression::StoredExtent;

#[derive(Default, Clone, Copy)]
pub(super) struct Span {
    start: u32,
    len: u32,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Record {
    first: u64,
    slot: u32,
    data: u32,
    entry_size: usize,
    view: BasketView,
    empty: bool,
}

pub(super) struct Catalog {
    records: BudgetArray<Record>,
    len: usize,
    origin: u64,
    tree: split::Span,
    stored: Option<StoredExtent>,
}

impl Catalog {
    pub(super) fn new(
        budget: &crate::MemoryBudget,
        origin: u64,
        tree: split::Span,
        stored: Option<StoredExtent>,
    ) -> Result<Self, Error> {
        Ok(Self {
            records: BudgetArray::filled(budget, 0, Record::default(), origin)?,
            len: 0,
            origin,
            tree,
            stored,
        })
    }

    fn push(&mut self, record: Record) -> Result<(), Error> {
        if self.len == self.records.as_slice().len() {
            // Grow with actual objects, never with a possibly sparse fMaxBaskets.
            let mut records = BudgetArray::filled(
                self.records.budget(),
                (self.len * 2).max(1),
                Record::default(),
                self.origin,
            )?;
            records.as_mut_slice()[..self.len].copy_from_slice(self.records.as_slice());
            self.records = records;
        }
        self.records.as_mut_slice()[self.len] = record;
        self.len += 1;
        Ok(())
    }

    pub(super) fn parse(
        &mut self,
        (mut array, count): (Wire<'_>, usize),
        map: &mut ObjectMap,
        branch: &[u8],
        capacity: usize,
        entries: layout::Index,
    ) -> Result<(Span, bool), Error> {
        let start = self.len;
        let mut supported = true;
        for slot in 0..count {
            let body = match array.pointer(map)? {
                Pointer::Null => continue,
                Pointer::Object {
                    class: b"TBasket",
                    body,
                } => body,
                _ => {
                    supported = false;
                    continue;
                }
            };
            if slot >= capacity {
                return Err(array.bad("resident basket outside branch index"));
            }
            let first = entries.get(array.bytes, slot);
            match Record::parse(body, branch, self.tree.name(array.bytes), slot, first) {
                Ok(Some(record)) => self.push(record)?,
                Ok(None) => {}
                Err(e) if e.kind == ErrorKind::Unsupported => supported = false,
                Err(e) => return Err(e),
            }
        }
        array.finish()?;
        if !supported {
            // Retain unrelated projections when this branch needs another streamer.
            self.len = start;
        }
        // Both counts are bounded by the enclosing counted TTree frame.
        Ok((
            Span {
                start: start as u32,
                len: (self.len - start) as u32,
            },
            supported,
        ))
    }

    pub(super) fn external_count(
        &self,
        span: Span,
        written: usize,
        body: &Wire<'_>,
    ) -> Result<usize, Error> {
        if span.is_empty() {
            return Ok(written);
        }
        let first = self.records.as_slice()[span.start as usize].slot as usize;
        if first > written || written > first + span.len as usize {
            return Err(body.bad("inconsistent resident basket index"));
        }
        Ok(first)
    }
}

impl Branch {
    pub(super) fn basket_count(self) -> usize {
        self.baskets + self.resident.len as usize
    }
}

impl Span {
    pub(super) fn is_empty(self) -> bool {
        self.len == 0
    }
    pub(super) fn records(self, m: &Metadata) -> &[Record] {
        let start = self.start as usize;
        &m.branches.resident.records.as_slice()[start..start + self.len as usize]
    }
    pub(super) fn covers_tail(self, m: &Metadata, b: Branch) -> bool {
        let mut next = indexed_u64(m, b.basket_entries, b.baskets);
        for (i, record) in self.records(m).iter().enumerate() {
            let slot = b.baskets + i;
            if record.slot as usize != slot
                || record.first != next
                || indexed_u64(m, b.basket_seeks, slot) != 0
                || indexed_u32(m, b.basket_bytes, slot) != 0
            {
                return false;
            }
            next = record.bounds().end;
        }
        next == m.entries
    }
    pub(super) fn overlapping(
        self,
        m: &Metadata,
        range: Range<u64>,
    ) -> impl Iterator<Item = &Record> {
        let records = self.records(m);
        let first = records.partition_point(|record| record.bounds().end <= range.start);
        records[first..]
            .iter()
            .take_while(move |record| record.first < range.end)
    }
}

impl Record {
    fn parse(
        mut body: Wire<'_>,
        branch: &[u8],
        tree: &[u8],
        slot: usize,
        first: u64,
    ) -> Result<Option<Self>, Error> {
        let BasketHeader {
            key_bytes,
            rows,
            last,
            entry_size,
            flag,
            ..
        } = BasketHeader::read(&mut body, branch, tree)?;
        let mut empty = false;
        let table = match flag {
            // A header-only copy of an external basket contains no entries here.
            0 => {
                body.finish()?;
                return Ok(None);
            }
            11 if rows != 0 => {
                if entry_size < rows || body.count()? != rows {
                    return Err(body.bad("resident basket offset table length"));
                }
                let start = body.at;
                empty = check_offsets(&mut body, rows, key_bytes, last)?;
                Some(start)
            }
            11 | 12 => None,
            _ => return Err(body.unsupported("resident basket flags")),
        };
        if (rows == 0 && last != key_bytes) || first > i64::MAX as u64 {
            return Err(body.bad("invalid resident basket coordinates"));
        }
        let data = body.at;
        body.take(last)?;
        body.finish()?;
        if rows == 0 {
            return Ok(None);
        }
        Ok(Some(Self {
            first,
            slot: slot as u32,
            data: data as u32,
            entry_size,
            empty,
            view: BasketView {
                key_bytes,
                rows,
                last,
                table,
            },
        }))
    }

    pub(super) fn bounds(&self) -> Range<u64> {
        self.first..self.first + self.view.rows as u64
    }

    pub(super) fn borrow<'a>(
        &self,
        m: &'a Metadata,
        layout: BasketEntries,
    ) -> Result<BasketRef<'a>, Error> {
        let catalog = &m.branches.resident;
        let data = self.data as usize;
        let bytes = m.bytes.as_slice();
        let view = self.view;
        let basket = BasketRef {
            raw: &bytes[data..data + view.last],
            offset: catalog.origin + data as u64,
            stored: catalog.stored,
            view,
            offsets: view.table.map(|at| &bytes[at..data]),
        };
        let valid = match layout {
            BasketEntries::Fixed(width) => {
                view.table.is_none()
                    && self.entry_size == width
                    && view.rows.checked_mul(width) == Some(view.last - view.key_bytes)
            }
            BasketEntries::Offsets => view.table.is_some() && !self.empty,
            BasketEntries::PossiblyEmpty => view.table.is_some(),
        };
        if !valid {
            return Err(basket.attribute(Error::new(
                ErrorKind::Malformed,
                "resident basket entry layout",
                basket.offset,
                view.last as u64,
            )));
        }
        Ok(basket)
    }
}
