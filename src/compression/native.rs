use crate::{Error, ErrorKind, MemoryBudget, Reservation, resources::BudgetArray};
use std::{
    alloc::{Layout, alloc, dealloc},
    cell::Cell,
    ffi::c_void,
    ptr,
};

pub(super) struct Contexts {
    pub workspace: &'static str,
    pub layout: &'static str,
    pub allocation: &'static str,
}

struct State {
    budget: MemoryBudget,
    offset: Cell<u64>,
    failure: Cell<Option<Error>>,
    contexts: Contexts,
}

/// The single-threaded native decoders call this budgeted, stable slot
/// synchronously. It must outlive each native context that uses it.
pub(super) struct Allocator {
    slot: BudgetArray<Option<State>>,
}

impl Allocator {
    pub(super) fn new(
        budget: &MemoryBudget,
        offset: u64,
        contexts: Contexts,
    ) -> Result<Self, Error> {
        let mut slot = BudgetArray::empty_slots(budget, 1)?;
        slot.as_mut_slice()[0] = Some(State {
            budget: budget.clone(),
            offset: Cell::new(offset),
            failure: Cell::new(None),
            contexts,
        });
        Ok(Self { slot })
    }

    fn state(&self) -> &State {
        self.slot.as_slice()[0]
            .as_ref()
            .expect("initialized native allocator")
    }

    pub(super) fn opaque(&self) -> *mut c_void {
        ptr::from_ref(self.state()).cast::<c_void>().cast_mut()
    }

    #[cfg(feature = "zstd")]
    pub(super) fn set_offset(&self, offset: u64) {
        self.state().offset.set(offset);
    }

    pub(super) fn take_failure(&self) -> Option<Error> {
        self.state().failure.take()
    }
}

// The qualified x86-64 GNU allocator profile provides malloc alignment.
// The stored header's padded size keeps the returned payload equally aligned.
#[repr(C, align(16))]
struct Allocation {
    layout: Layout,
    _charge: Reservation,
}

#[cfg(feature = "zstd")]
pub(super) unsafe extern "C" fn allocate(opaque: *mut c_void, bytes: usize) -> *mut c_void {
    // SAFETY: The decoder supplies a live budgeted slot from Allocator::opaque.
    unsafe { allocate_items(opaque, 1, bytes) }
}

pub(super) unsafe fn allocate_items(opaque: *mut c_void, count: usize, item: usize) -> *mut c_void {
    // SAFETY: The caller supplies the slot from Allocator::opaque, and the
    // native decoder never calls concurrently or after context destruction.
    let state = unsafe { &*opaque.cast::<State>() };
    let offset = state.offset.get();
    let bytes = count.checked_mul(item);
    let layout = bytes
        .and_then(|bytes| size_of::<Allocation>().checked_add(bytes.max(1)))
        .and_then(|total| Layout::from_size_align(total, align_of::<Allocation>()).ok());
    let Some(layout) = layout else {
        state.failure.set(Some(Error::new(
            ErrorKind::ResourceLimit,
            state.contexts.layout,
            offset,
            bytes.map_or(u64::MAX, |bytes| bytes as u64),
        )));
        return ptr::null_mut();
    };
    let charge =
        match state
            .budget
            .reserve_at(layout.size() as u64, state.contexts.workspace, offset)
        {
            Ok(charge) => charge,
            Err(error) => {
                state.failure.set(Some(error));
                return ptr::null_mut();
            }
        };
    // SAFETY: Layout is checked, nonzero and admitted under the owner budget.
    let raw = unsafe { alloc(layout) };
    if raw.is_null() {
        state.failure.set(Some(Error::new(
            ErrorKind::Allocation,
            state.contexts.allocation,
            offset,
            layout.size() as u64,
        )));
        return ptr::null_mut();
    }
    // SAFETY: We own the entire allocation. The aligned header is private,
    // and the remaining aligned bytes are the payload handed to the decoder.
    unsafe {
        raw.cast::<Allocation>().write(Allocation {
            layout,
            _charge: charge,
        });
        raw.add(size_of::<Allocation>()).cast()
    }
}

pub(super) unsafe extern "C" fn release(_opaque: *mut c_void, address: *mut c_void) {
    if address.is_null() {
        return;
    }
    // SAFETY: The native decoder passes back each live payload from this
    // allocator once. Drop its charge only after freeing the matching layout.
    unsafe {
        let raw = address.cast::<u8>().sub(size_of::<Allocation>());
        let allocation = raw.cast::<Allocation>().read();
        dealloc(raw, allocation.layout);
        drop(allocation);
    }
}
