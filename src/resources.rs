use crate::{Error, ErrorKind};
use std::cell::Cell;
use std::num::NonZeroU64;

/// Explicit finite owner limit. Automatic capacity detection belongs to the
/// subsequent budgeting slice; this slice has no implicit budget.
#[derive(Debug, Clone, Copy)]
pub struct ReadOptions {
    pub(crate) budget: NonZeroU64,
}

impl ReadOptions {
    pub fn with_budget(bytes: u64) -> Result<Self, Error> {
        let budget = NonZeroU64::new(bytes).ok_or_else(|| {
            Error::new(
                ErrorKind::ResourceLimit,
                "owner budget must be nonzero",
                0,
                bytes,
            )
        })?;
        Ok(Self { budget })
    }
    pub fn budget_bytes(self) -> u64 {
        self.budget.get()
    }
}

/// Framework metadata storage and fixed opening workspace. Excludes caller
/// source storage, allocator overhead, diagnostics and process/runtime stacks.
/// This accounting limit is distinct from process RSS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accounting {
    pub limit_bytes: u64,
    pub retained_bytes: u64,
    pub peak_bytes: u64,
}

/// Sequential file-owner admission, shared by every borrowed directory view.
pub(crate) struct Scope {
    limit: u64,
    retained: Cell<u64>,
    peak: Cell<u64>,
}

impl Scope {
    pub(crate) fn new(accounting: Accounting) -> Self {
        Self {
            limit: accounting.limit_bytes,
            retained: Cell::new(accounting.retained_bytes),
            peak: Cell::new(accounting.peak_bytes),
        }
    }
    pub(crate) fn snapshot(&self) -> Accounting {
        Accounting {
            limit_bytes: self.limit,
            retained_bytes: self.retained.get(),
            peak_bytes: self.peak.get(),
        }
    }
    pub(crate) fn reserve(
        &self,
        bytes: u64,
        context: &'static str,
        offset: u64,
    ) -> Result<Charge<'_>, Error> {
        let next = self
            .retained
            .get()
            .checked_add(bytes)
            .ok_or_else(|| Error::new(ErrorKind::ResourceLimit, context, offset, bytes))?;
        admit(self.limit, next, context, offset)?;
        self.retained.set(next);
        self.peak.set(self.peak.get().max(next));
        Ok(Charge { scope: self, bytes })
    }
}

pub(crate) struct Charge<'a> {
    scope: &'a Scope,
    bytes: u64,
}
impl Drop for Charge<'_> {
    fn drop(&mut self) {
        self.scope
            .retained
            .set(self.scope.retained.get() - self.bytes);
    }
}

pub(crate) fn admit(
    limit: u64,
    bytes: u64,
    context: &'static str,
    offset: u64,
) -> Result<(), Error> {
    if bytes > limit {
        Err(Error::new(ErrorKind::ResourceLimit, context, offset, bytes))
    } else {
        Ok(())
    }
}

/// Allocate precisely the admitted layout, without Vec growth or a temporary
/// second allocation. Allocator bookkeeping/physical rounding is excluded.
pub(crate) fn zeroed_bytes(size: usize, offset: u64) -> Result<Box<[u8]>, Error> {
    if size == 0 {
        return Ok(Box::default());
    }
    let layout = std::alloc::Layout::array::<u8>(size).map_err(|_| {
        Error::new(
            ErrorKind::Allocation,
            "metadata allocation layout",
            offset,
            size as u64,
        )
    })?;
    // SAFETY: layout is nonzero and valid. The null result is handled, and the
    // allocation is fully initialized before any reference is constructed.
    let pointer = unsafe { std::alloc::alloc_zeroed(layout) };
    if pointer.is_null() {
        return Err(Error::new(
            ErrorKind::Allocation,
            "metadata allocation failed",
            offset,
            size as u64,
        ));
    }
    let slice = std::ptr::slice_from_raw_parts_mut(pointer, size);
    // SAFETY: this unique allocation uses the global allocator and the exact
    // Box<[u8]> layout. Box owns and deallocates it, including on read failure.
    Ok(unsafe { Box::from_raw(slice) })
}
