//! Read options, memory accounting, parallelism and cancellation.
//!
//! [`ReadOptions`] controls a file's limits. [`Accounting`] reports retained
//! memory and reservations, including batches still held by the caller.

pub use crate::cancellation::CancellationToken;
pub use crate::parallel::ParallelOptions;

use crate::{Error, ErrorKind};
use std::cell::Cell;
use std::num::NonZeroU64;
use std::rc::Rc;

/// The sampled capacity used to resolve an automatic file-owner budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CapacityBasis {
    pub physical_bytes: u64,
    pub container_ceiling_bytes: Option<u64>,
    pub usable_capacity_bytes: u64,
    pub cgroup_kind: Option<CgroupKind>,
    pub checked_controls: u64,
}

/// The Linux cgroup hierarchy used to determine the process memory ceiling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CgroupKind {
    V1,
    V2,
}

/// Opening-time provenance; later explicit limit changes do not rewrite it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetBasis {
    Explicit { initial_limit_bytes: u64 },
    Automatic(CapacityBasis),
}

#[derive(Debug)]
pub(crate) struct OwnerIdentity {
    _private: u8,
}

struct BudgetState {
    limit: Cell<u64>,
    retained: Cell<u64>,
    peak: Cell<u64>,
    basis: Cell<BudgetBasis>,
    identity: OwnerIdentity,
}

/// A shared sequential accounting controller. Cloning it does not duplicate
/// charges or establish another limit. Reservations and buffers retain it.
#[derive(Clone)]
pub struct MemoryBudget {
    inner: Rc<BudgetState>,
}

impl MemoryBudget {
    pub fn new(limit: u64) -> Result<Self, Error> {
        if limit == 0 {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "memory limit must be nonzero",
                0,
                0,
            ));
        }
        let control =
            (std::mem::size_of::<BudgetState>() + 2 * std::mem::size_of::<usize>()) as u64;
        admit(limit, control, "memory accounting controller", 0)?;
        Ok(Self {
            inner: Rc::new(BudgetState {
                limit: Cell::new(limit),
                retained: Cell::new(control),
                peak: Cell::new(control),
                basis: Cell::new(BudgetBasis::Explicit {
                    initial_limit_bytes: limit,
                }),
                identity: OwnerIdentity { _private: 0 },
            }),
        })
    }
    pub fn snapshot(&self) -> Accounting {
        Accounting {
            limit_bytes: self.inner.limit.get(),
            retained_bytes: self.inner.retained.get(),
            peak_bytes: self.inner.peak.get(),
        }
    }
    pub fn basis(&self) -> BudgetBasis {
        self.inner.basis.get()
    }
    /// Existing ownership survives reduction below live usage. Further
    /// admission fails until storage is released or the caller raises the limit.
    pub fn set_limit(&self, bytes: u64) -> Result<(), Error> {
        if bytes == 0 {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "memory limit must be nonzero",
                0,
                0,
            ));
        }
        self.inner.limit.set(bytes);
        Ok(())
    }
    pub fn reserve(&self, bytes: u64) -> Result<Reservation, Error> {
        self.reserve_at(bytes, "memory reservation", 0)
    }
    pub(crate) fn reserve_at(
        &self,
        bytes: u64,
        context: &'static str,
        offset: u64,
    ) -> Result<Reservation, Error> {
        self.check_at(bytes, context, offset)?;
        let next = self.inner.retained.get() + bytes;
        self.inner.retained.set(next);
        self.inner.peak.set(self.inner.peak.get().max(next));
        Ok(Reservation {
            budget: self.clone(),
            bytes,
        })
    }
    pub(crate) fn check_at(
        &self,
        bytes: u64,
        context: &'static str,
        offset: u64,
    ) -> Result<(), Error> {
        let next = self
            .inner
            .retained
            .get()
            .checked_add(bytes)
            .ok_or_else(|| Error::new(ErrorKind::ResourceLimit, context, offset, bytes))?;
        admit(self.inner.limit.get(), next, context, offset)
    }
    pub fn allocate_buffer(&self, bytes: usize) -> Result<BudgetBuffer, Error> {
        self.allocate_at(bytes, "buffer allocation", 0)
    }
    pub(crate) fn allocate_at(
        &self,
        bytes: usize,
        context: &'static str,
        offset: u64,
    ) -> Result<BudgetBuffer, Error> {
        let charge = self.reserve_at(bytes as u64, context, offset)?;
        let data = zeroed_bytes(bytes, offset)?;
        Ok(BudgetBuffer { data, charge })
    }
    pub(crate) fn identity(&self) -> &OwnerIdentity {
        &self.inner.identity
    }
    pub(crate) fn set_basis(&self, basis: BudgetBasis) {
        self.inner.basis.set(basis);
    }
}

/// Admission for cooperating external workspace. Drop releases the charge;
/// moving it with an allocation transfers ownership without charging twice.
pub struct Reservation {
    budget: MemoryBudget,
    bytes: u64,
}
impl Reservation {
    pub(crate) fn owner(&self) -> &OwnerIdentity {
        self.budget.identity()
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub(crate) fn release(&mut self) {
        let bytes = std::mem::take(&mut self.bytes);
        self.budget
            .inner
            .retained
            .set(self.budget.inner.retained.get() - bytes);
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.release();
    }
}

/// Initialized storage charged to one owner. Replacement growth admits both
/// allocations; failure preserves the old buffer and its contents.
pub struct BudgetBuffer {
    data: Box<[u8]>,
    charge: Reservation,
}
impl BudgetBuffer {
    pub(crate) fn release(&mut self) {
        self.data = Box::default();
        self.charge.release();
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.data
    }
    pub fn resize(&mut self, bytes: usize) -> Result<(), Error> {
        if bytes == self.len() {
            return Ok(());
        }
        let mut replacement = self.charge.budget.allocate_buffer(bytes)?;
        let keep = self.len().min(bytes);
        replacement.data[..keep].copy_from_slice(&self.data[..keep]);
        *self = replacement;
        Ok(())
    }
    pub(crate) fn budget(&self) -> &MemoryBudget {
        &self.charge.budget
    }
}

/// Opening-time budget selection. Defaults sample capacity once per file;
/// explicit limits bypass capacity detection completely.
#[derive(Debug, Clone, Default)]
pub struct ReadOptions {
    pub(crate) budget: Option<NonZeroU64>,
    pub(crate) cancellation: Option<crate::CancellationToken>,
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
        Ok(Self {
            budget: Some(budget),
            cancellation: None,
        })
    }
    pub fn budget_bytes(&self) -> Option<u64> {
        self.budget.map(NonZeroU64::get)
    }

    /// Use this token for the file's reads and batch publication.
    pub fn with_cancellation(mut self, token: crate::CancellationToken) -> Self {
        self.cancellation = Some(token);
        self
    }
}

/// Live allocations plus active reservations under one owner. Peak is
/// historical and can exceed a subsequently reduced limit. Includes controller,
/// catalog/control storage, buffers and fixed opening/probe byte workspace.
/// Excludes caller source storage, allocator overhead/rounding, bounded
/// diagnostics, ordinary runtime stacks and OS caches; this is not process RSS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accounting {
    pub limit_bytes: u64,
    pub retained_bytes: u64,
    pub peak_bytes: u64,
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

/// Exact, initialized typed storage for native columns and format descriptors.
/// Copy elements cannot run destructors or allocate while initializing slots.
pub(crate) struct BudgetArray<T> {
    data: Box<[T]>,
    _charge: Reservation,
}
impl<T: Copy> BudgetArray<T> {
    pub(crate) fn filled(
        budget: &MemoryBudget,
        len: usize,
        value: T,
        offset: u64,
    ) -> Result<Self, Error> {
        let layout = std::alloc::Layout::array::<T>(len).map_err(|_| {
            Error::new(
                ErrorKind::Allocation,
                "typed storage layout",
                offset,
                len as u64,
            )
        })?;
        let charge = budget.reserve_at(layout.size() as u64, "typed storage", offset)?;
        let data = if len == 0 {
            Box::default()
        } else {
            assert!(
                layout.size() != 0,
                "internal typed storage requires nonzero-sized elements"
            );
            // SAFETY: the layout is valid and nonzero. Each slot is initialized
            // with Copy data before a Box or a reference is created. No element
            // initialization can panic. Box deallocates with this exact layout.
            unsafe {
                let pointer = std::alloc::alloc(layout).cast::<T>();
                if pointer.is_null() {
                    return Err(Error::new(
                        ErrorKind::Allocation,
                        "typed storage allocation",
                        offset,
                        layout.size() as u64,
                    ));
                }
                for index in 0..len {
                    pointer.add(index).write(value);
                }
                Box::from_raw(std::ptr::slice_from_raw_parts_mut(pointer, len))
            }
        };
        Ok(Self {
            data,
            _charge: charge,
        })
    }
}
impl<T> BudgetArray<T> {
    pub(crate) fn release(&mut self) {
        self.data = Box::default();
        self._charge.release();
    }

    pub(crate) fn budget(&self) -> &MemoryBudget {
        &self._charge.budget
    }
    pub(crate) fn as_slice(&self) -> &[T] {
        &self.data
    }
    pub(crate) fn as_mut_slice(&mut self) -> &mut [T] {
        &mut self.data
    }
}
impl<T> BudgetArray<Option<T>> {
    pub(crate) fn empty_slots(budget: &MemoryBudget, len: usize) -> Result<Self, Error> {
        let layout = std::alloc::Layout::array::<Option<T>>(len)
            .map_err(|_| Error::codec(ErrorKind::Allocation, "optional typed storage layout"))?;
        let charge = budget.reserve(layout.size() as u64)?;
        let data = if len == 0 {
            Box::default()
        } else {
            assert!(
                layout.size() != 0,
                "optional typed storage requires nonzero sized slots"
            );
            // SAFETY: admit the exact nonzero layout before allocation, initialize
            // every slot to None (infallible), then transfer it to the matching Box.
            unsafe {
                let pointer = std::alloc::alloc(layout).cast::<Option<T>>();
                if pointer.is_null() {
                    return Err(Error::codec(
                        ErrorKind::Allocation,
                        "optional typed storage allocation",
                    ));
                }
                for index in 0..len {
                    pointer.add(index).write(None);
                }
                Box::from_raw(std::ptr::slice_from_raw_parts_mut(pointer, len))
            }
        };
        Ok(Self {
            data,
            _charge: charge,
        })
    }
}
