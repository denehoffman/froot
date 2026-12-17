//! Optional storage for sequential fixed-width projections.
use super::pages::{Page, PageBuffer};
use crate::{Error, ErrorKind, MemoryBudget, resources::BudgetArray};

/// Slots are private to one scan and indexed by projection position. Each
/// slot always refers to the same field, even if its encoding changes.
pub(super) struct ScanCache {
    slots: BudgetArray<Option<FieldCache>>,
    per_field: usize,
}

impl ScanCache {
    pub(super) fn new(
        budget: &MemoryBudget,
        fields: usize,
        limit: usize,
    ) -> Result<Option<Self>, Error> {
        let share = limit / fields;
        let descriptor = size_of::<Option<FieldCache>>();
        if share <= descriptor {
            return Ok(None);
        }
        match BudgetArray::empty_slots(budget, fields) {
            Ok(slots) => Ok(Some(Self {
                slots,
                per_field: share - descriptor,
            })),
            Err(error) if error.kind == ErrorKind::ResourceLimit => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(super) fn field(&mut self, index: usize) -> &mut FieldCache {
        self.slots.as_mut_slice()[index].get_or_insert_with(|| FieldCache {
            limit: self.per_field,
            ..FieldCache::default()
        })
    }
}

/// Only the index of the current cluster and the last page can be reused.
/// A default slot (zero limit) disables retention for explicit readers.
#[derive(Default)]
pub(super) struct FieldCache {
    limit: usize,
    // Exclusive end in global entries. Page coordinates are in elements.
    pub(super) index: Option<(u64, BudgetArray<Page>)>,
    pub(super) packed: PageBuffer,
}

impl FieldCache {
    pub(super) fn keep_index(&mut self, end: u64, pages: BudgetArray<Page>) {
        if size_of_val(pages.as_slice()) <= self.limit {
            self.index = Some((end, pages));
        }
    }

    pub(super) fn available(&self) -> usize {
        self.limit
            - self
                .index
                .as_ref()
                .map_or(0, |(_, pages)| size_of_val(pages.as_slice()))
    }
}
