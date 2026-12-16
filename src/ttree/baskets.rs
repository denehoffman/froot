//! Shared traversal for primitive, structural and object branches.
use super::*;

impl<S: ByteSource> BatchReader<'_, S> {
    /// Visit each requested entry exactly once, in order. The callback receives
    /// the absolute entry number and its byte range in the decoded basket.
    pub(super) fn visit_entries(
        &self,
        branch: Branch,
        layout: BasketEntries,
        count: usize,
        cache: &mut BasketCache,
        fetch: Option<&parallel::FetchPlan<S>>,
        mut visit: impl FnMut(&BasketRef<'_>, u64, Range<usize>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let stop = self.next + count as u64;
        let mut queue = None;
        let mut visited = 0;
        let mut consume = |basket: BasketRef<'_>, bounds: Range<u64>| -> Result<(), Error> {
            for entry in bounds.start.max(self.next)..bounds.end.min(stop) {
                let row = (entry - bounds.start) as usize;
                let bytes = match layout {
                    BasketEntries::Fixed(width) => {
                        let start = basket.view.key_bytes + row * width;
                        start..start + width
                    }
                    BasketEntries::Offsets | BasketEntries::PossiblyEmpty => basket.entry(row),
                };
                visit(&basket, entry, bytes)?;
                visited += 1;
            }
            Ok(())
        };
        for (i, bounds) in overlapping_baskets(&self.metadata, branch, self.next..stop) {
            let fetched = match fetch {
                Some(plan) => plan.load(&mut queue, self.file, &self.metadata, branch, i, stop)?,
                None => None,
            };
            let basket = match fetched {
                Some(data) => {
                    BasketView::validate(self.file, &self.metadata, branch, i, layout, data)?
                }
                None => cache.load(self.file, &self.metadata, branch, i, layout)?,
            };
            consume(basket.as_ref(), bounds.clone())?;
            cache.keep(branch, i, layout, basket, bounds.end > stop);
        }
        for resident in branch.resident.overlapping(&self.metadata, self.next..stop) {
            self.file
                .check_cancelled("reading resident TTree basket", self.metadata.key_offset)?;
            consume(resident.borrow(&self.metadata, layout)?, resident.bounds())?;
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
