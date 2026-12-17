use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
struct BasketKey {
    branch: usize,
    basket: usize,
    layout: BasketEntries,
}
struct CachedBasket {
    key: BasketKey,
    basket: LoadedBasket,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Retention {
    Recent,
    Spanning,
}

struct Store {
    retention: Retention,
    slots: BudgetArray<Option<CachedBasket>>,
    next: usize,
    bytes: usize,
    limit: usize,
}

/// A reader-local cache of validated basket bytes. The source, tree, and
/// physical branch inventory are fixed for its lifetime.
#[derive(Default)]
pub(super) struct BasketCache(Option<Store>);
impl BasketCache {
    pub(super) fn new(
        budget: &crate::MemoryBudget,
        selections: usize,
        bytes: usize,
        retention: Retention,
    ) -> Result<Self, Error> {
        let descriptor_bytes = std::mem::size_of::<Option<CachedBasket>>();
        let slots = selections.min(bytes / descriptor_bytes);
        if slots == 0 {
            return Ok(Self::default());
        }
        match BudgetArray::empty_slots(budget, slots) {
            Ok(storage) => Ok(Self(Some(Store {
                retention,
                slots: storage,
                next: 0,
                bytes: 0,
                limit: bytes - slots * descriptor_bytes,
            }))),
            Err(error) if error.kind == ErrorKind::ResourceLimit => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    pub(super) fn retained_bytes(&self) -> usize {
        self.0.as_ref().map_or(0, |store| {
            store.bytes + std::mem::size_of_val(store.slots.as_slice())
        })
    }

    /// Drop optional cache storage, including descriptors, when necessary work
    /// cannot fit. The same interval is retried with the cache disabled.
    pub(super) fn release(&mut self) -> bool {
        self.0.take().is_some()
    }

    /// Borrow a validated basket in place for a lazy read. A cache miss
    /// falls back to the ordinary on-disk and resident basket traversal.
    #[inline]
    pub(super) fn covering(
        &self,
        metadata: &Metadata,
        branch: &Branch,
        layout: BasketEntries,
        entry: u64,
    ) -> Option<(BasketRef<'_>, usize)> {
        let store = self.0.as_ref()?;
        for cached in store.slots.as_slice().iter().flatten() {
            if cached.key.branch != branch.name_start || cached.key.layout != layout {
                continue;
            }
            let first = indexed_u64(metadata, branch.basket_entries, cached.key.basket);
            if let Some(row) = entry.checked_sub(first)
                && row < cached.basket.view.rows as u64
            {
                return Some((cached.basket.as_ref(), row as usize));
            }
        }
        None
    }

    pub(super) fn load<S: ByteSource>(
        &mut self,
        file: &RootFile<S>,
        metadata: &Metadata,
        branch: Branch,
        basket: usize,
        layout: BasketEntries,
    ) -> Result<LoadedBasket, Error> {
        file.check_cancelled("loading TTree basket", metadata.key_offset)?;
        let key = BasketKey {
            branch: branch.name_start,
            basket,
            layout,
        };
        let mut reuse = None;
        if let Some(store) = &mut self.0
            && store.bytes != 0
        {
            if let Some(index) = store
                .slots
                .as_slice()
                .iter()
                .position(|slot| slot.as_ref().is_some_and(|cached| cached.key == key))
            {
                return Ok(store.take(index).expect("cache hit").basket);
            }
            if store.slots.as_slice().iter().all(Option::is_some) {
                let candidate = store.take(store.next).expect("full cache").basket;
                // The evicted basket owns its buffer exclusively. Reuse the
                // reservation for either the next read or its expanded bytes.
                reuse = Some(candidate.raw);
            }
        }
        BasketView::load_reusing(file, metadata, branch, basket, layout, reuse)
    }

    pub(super) fn keep(
        &mut self,
        branch: Branch,
        basket: usize,
        layout: BasketEntries,
        loaded: LoadedBasket,
        spans_batch: bool,
    ) {
        let Some(store) = &mut self.0 else {
            return;
        };
        if store.retention == Retention::Spanning && !spans_batch {
            return;
        }
        let bytes = loaded.raw.len();
        if bytes > store.limit {
            return;
        }
        while store.bytes > store.limit - bytes {
            store.take(store.next);
            store.advance();
        }
        let index = store
            .slots
            .as_slice()
            .iter()
            .position(Option::is_none)
            .unwrap_or(store.next);
        store.take(index);
        store.slots.as_mut_slice()[index] = Some(CachedBasket {
            key: BasketKey {
                branch: branch.name_start,
                basket,
                layout,
            },
            basket: loaded,
        });
        store.bytes += bytes;
        if index == store.next {
            store.advance();
        }
    }
}
impl Store {
    fn take(&mut self, index: usize) -> Option<CachedBasket> {
        let basket = self.slots.as_mut_slice()[index].take()?;
        self.bytes -= basket.basket.raw.len();
        Some(basket)
    }
    fn advance(&mut self) {
        self.next = (self.next + 1) % self.slots.as_slice().len();
    }
}
