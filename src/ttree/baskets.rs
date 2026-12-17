//! Shared traversal for primitive, structural and object branches.
use super::*;

/// The physical source entries for one compact batch, shared across
/// projected branches, counters and split members.
pub(super) struct ReadWindow<'a> {
    pub cache: &'a mut BasketCache,
    pub selected: Option<&'a [u64]>,
}

impl ReadWindow<'_> {
    pub fn range(&self, start: u64, count: usize) -> Range<u64> {
        match self.selected {
            Some(ids) => {
                debug_assert_eq!(ids.len(), count);
                debug_assert_eq!(ids[0], start);
                start..ids[count - 1] + 1
            }
            None => start..start + count as u64,
        }
    }
}

impl BasketRef<'_> {
    fn row_range(&self, layout: BasketEntries, row: usize) -> Range<usize> {
        match layout {
            BasketEntries::Fixed(width) => {
                let start = self.view.key_bytes + row * width;
                start..start + width
            }
            BasketEntries::Offsets | BasketEntries::PossiblyEmpty => self.entry(row),
        }
    }
}

impl<S: ByteSource> BatchReader<'_, S> {
    /// The lazy reader checks cancellation before every access. Avoid a
    /// fresh index search and cache removal for each item in the same basket.
    #[inline]
    pub(super) fn read_entry<T>(
        &self,
        cache: &mut BasketCache,
        layout: BasketEntries,
        mut decode: impl FnMut(&BasketRef<'_>, Range<usize>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let branch = &self.metadata.branches.as_slice()[self.physical.index];
        if let Some((basket, row)) = cache.covering(&self.metadata, branch, layout, self.next) {
            return decode(&basket, basket.row_range(layout, row));
        }
        let mut result = None;
        self.visit_entries(
            *branch,
            layout,
            1,
            &mut ReadWindow {
                cache,
                selected: None,
            },
            None,
            |basket, _, _, bytes| {
                result = Some(decode(basket, bytes)?);
                Ok(())
            },
        )?;
        Ok(result.expect("visited one entry"))
    }

    /// Visit each requested entry exactly once, in order. The callback receives
    /// the source entry, its compact output row and its bytes in the basket.
    pub(super) fn visit_entries(
        &self,
        branch: Branch,
        layout: BasketEntries,
        count: usize,
        window: &mut ReadWindow<'_>,
        fetch: Option<&parallel::FetchPlan<S>>,
        mut visit: impl FnMut(&BasketRef<'_>, u64, usize, Range<usize>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let stop = window.range(self.next, count).end;
        let selected = window.selected;
        let cache = &mut window.cache;
        let mut queue = None;
        let mut visited = 0;
        // For sparse scans skip the entire basket before loading or inflating it.
        // All physical branches visit the same increasing list of source entries.
        let needed = |end, at| selected.is_none_or(|ids| ids.get(at).is_some_and(|&id| id < end));
        let mut consume =
            |basket: BasketRef<'_>, bounds: Range<u64>, mut at: usize| -> Result<usize, Error> {
                let first = at;
                let mut decode = |entry: u64| {
                    let row = (entry - bounds.start) as usize;
                    let bytes = basket.row_range(layout, row);
                    visit(&basket, entry, at, bytes)?;
                    at += 1;
                    Ok::<_, Error>(())
                };
                if let Some(ids) = selected {
                    for &entry in &ids[first..] {
                        if entry >= bounds.end {
                            break;
                        }
                        decode(entry)?;
                    }
                } else {
                    for entry in bounds.start.max(self.next)..bounds.end.min(stop) {
                        decode(entry)?;
                    }
                }
                Ok(at)
            };
        for (i, bounds) in overlapping_baskets(&self.metadata, branch, self.next..stop) {
            if !needed(bounds.end, visited) {
                continue;
            }
            let fetched = match fetch {
                Some(plan) => plan.load(&mut queue, self.file, &self.metadata, branch, i, stop)?,
                None => None,
            };
            let basket = match fetched {
                Some(data) => {
                    BasketView::validate(self.file, &self.metadata, branch, i, layout, data, None)?
                }
                None => cache.load(self.file, &self.metadata, branch, i, layout)?,
            };
            visited = consume(basket.as_ref(), bounds.clone(), visited)?;
            cache.keep(branch, i, layout, basket, bounds.end > stop);
        }
        for resident in branch.resident.overlapping(&self.metadata, self.next..stop) {
            if !needed(resident.bounds().end, visited) {
                continue;
            }
            self.file
                .check_cancelled("reading resident TTree basket", self.metadata.key_offset)?;
            visited = consume(
                resident.borrow(&self.metadata, layout)?,
                resident.bounds(),
                visited,
            )?;
        }
        if visited != count {
            return Err(Error::new(
                ErrorKind::Malformed,
                "incomplete basket entry coverage",
                self.metadata.key_offset,
                count as u64,
            ));
        }
        Ok(())
    }
}

/// Yield the physical index and entry bounds of each intersecting basket.
/// Preparation validated the strictly increasing starts and final sentinel.
/// Search the stored big-endian index directly, without a per-reader copy.
fn overlapping_baskets(
    metadata: &Metadata,
    branch: Branch,
    entries: Range<u64>,
) -> impl Iterator<Item = (usize, Range<u64>)> + '_ {
    let index = &metadata.bytes.as_slice()[branch.basket_entries.start as usize..];
    let first = if entries.is_empty() {
        branch.baskets
    } else if branch.basket_entries.narrow {
        index.as_chunks::<4>().0[1..=branch.baskets]
            .partition_point(|&end| u64::from(u32::from_be_bytes(end)) <= entries.start)
    } else {
        index.as_chunks::<8>().0[1..=branch.baskets]
            .partition_point(|&end| u64::from_be_bytes(end) <= entries.start)
    };
    (first..branch.baskets)
        .map(move |i| {
            let bound = |i| super::indexed_u64(metadata, branch.basket_entries, i);
            (i, bound(i)..bound(i + 1))
        })
        .take_while(move |(_, range)| range.start < entries.end)
}
