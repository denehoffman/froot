use super::Block;
use crate::{Error, ErrorKind, MemoryBudget, Reservation, resources::BudgetArray};
use std::{
    alloc::{Layout, alloc, dealloc},
    cell::Cell,
    ffi::c_void,
    ptr::{self, NonNull},
};
use zstd_sys as ffi;

const NATIVE_VERSION: u32 = 10507;
const OUTPUT_CHUNK: usize = 128 * 1024;
const FRAME_MAGIC: &[u8] = &[0x28, 0xb5, 0x2f, 0xfd];

/// The bundled single-threaded decoder calls this owner state synchronously.
/// The budgeted slot keeps its address stable until after ZSTD_freeDCtx.
struct Allocator {
    budget: MemoryBudget,
    offset: Cell<u64>,
    failure: Cell<Option<Error>>,
}

// The qualified x86-64 GNU allocator profile provides malloc alignment.
// The stored header's padded size keeps the returned payload equally aligned.
#[repr(C, align(16))]
struct Allocation {
    layout: Layout,
    _charge: Reservation,
}

unsafe extern "C" fn allocate(opaque: *mut c_void, bytes: usize) -> *mut c_void {
    // SAFETY: Decoder installs a stable pointer to its live Allocator and the
    // bundled decoder never calls it concurrently or after context destruction.
    let state = unsafe { &*opaque.cast::<Allocator>() };
    let offset = state.offset.get();
    let layout = size_of::<Allocation>()
        .checked_add(bytes.max(1))
        .and_then(|total| Layout::from_size_align(total, align_of::<Allocation>()).ok());
    let Some(layout) = layout else {
        state.failure.set(Some(Error::new(
            ErrorKind::ResourceLimit,
            "ROOT Zstandard native allocation layout exceeds capacity",
            offset,
            bytes as u64,
        )));
        return ptr::null_mut();
    };
    let charge = match state.budget.reserve_at(
        layout.size() as u64,
        "ROOT Zstandard native workspace",
        offset,
    ) {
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
            "ROOT Zstandard native allocation failed",
            offset,
            layout.size() as u64,
        )));
        return ptr::null_mut();
    }
    // SAFETY: We own the entire allocation. The aligned header is private,
    // and the remaining aligned bytes are the payload handed to Zstandard.
    unsafe {
        raw.cast::<Allocation>().write(Allocation {
            layout,
            _charge: charge,
        });
        raw.add(size_of::<Allocation>()).cast()
    }
}

unsafe extern "C" fn release(_opaque: *mut c_void, address: *mut c_void) {
    if address.is_null() {
        return;
    }
    // SAFETY: Zstandard passes back each live payload from allocate once.
    // Move out the header, deallocate the matching layout, then drop its charge.
    unsafe {
        let raw = address.cast::<u8>().sub(size_of::<Allocation>());
        let allocation = raw.cast::<Allocation>().read();
        dealloc(raw, allocation.layout);
        drop(allocation);
    }
}

pub(super) struct Decoder {
    context: NonNull<ffi::ZSTD_DCtx>,
    allocator: BudgetArray<Option<Allocator>>,
}

impl Decoder {
    pub(super) fn new(budget: &MemoryBudget, offset: u64) -> Result<Self, Error> {
        // SAFETY: This version query has no pointer arguments or side effects.
        if unsafe { ffi::ZSTD_versionNumber() } != NATIVE_VERSION {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "unqualified ROOT Zstandard library version",
                offset,
                0,
            ));
        }
        let mut allocator = BudgetArray::empty_slots(budget, 1)?;
        let state = allocator.as_mut_slice()[0].insert(Allocator {
            budget: budget.clone(),
            offset: Cell::new(offset),
            failure: Cell::new(None),
        });
        let memory = ffi::ZSTD_customMem {
            customAlloc: Some(allocate),
            customFree: Some(release),
            opaque: ptr::from_mut(state).cast(),
        };
        // SAFETY: Both callbacks are provided, never unwind, and refer to a
        // stable state that outlives the entire context and all its allocations.
        let context = unsafe { ffi::ZSTD_createDCtx_advanced(memory) };
        let context = NonNull::new(context).ok_or_else(|| {
            state.failure.take().unwrap_or_else(|| {
                Error::new(
                    ErrorKind::Allocation,
                    "creating ROOT Zstandard context failed",
                    offset,
                    0,
                )
            })
        })?;
        Ok(Self { context, allocator })
    }

    pub(super) fn decode(&mut self, block: Block<'_>, target: &mut [u8]) -> Result<(), Error> {
        let fail = |kind, context| Error::new(kind, context, block.offset, block.body.len() as u64);
        if !block.body.starts_with(FRAME_MAGIC) {
            return Err(fail(
                ErrorKind::Malformed,
                "invalid ROOT Zstandard frame magic",
            ));
        }
        // SAFETY: The source slice is live for its given length. The query
        // reads only its frame header, without needing a decoder or workspace.
        if unsafe { ffi::ZSTD_getDictID_fromFrame(block.body.as_ptr().cast(), block.body.len()) }
            != 0
        {
            return Err(fail(
                ErrorKind::Unsupported,
                "ROOT Zstandard frame requires a dictionary",
            ));
        }
        let state = self.allocator.as_slice()[0]
            .as_ref()
            .expect("initialized Zstandard allocator");
        state.offset.set(block.offset);
        // SAFETY: The live context belongs exclusively to this decoder.
        let reset = unsafe {
            ffi::ZSTD_DCtx_reset(
                self.context.as_ptr(),
                ffi::ZSTD_ResetDirective::ZSTD_reset_session_only,
            )
        };
        // SAFETY: This query classifies a native status without reading memory.
        if unsafe { ffi::ZSTD_isError(reset) } != 0 {
            return Err(fail(
                ErrorKind::Configuration,
                "resetting ROOT Zstandard decoder failed",
            ));
        }

        let mut input = ffi::ZSTD_inBuffer {
            src: block.body.as_ptr().cast(),
            size: block.body.len(),
            pos: 0,
        };
        let mut produced = 0;
        loop {
            let available = (target.len() - produced).min(OUTPUT_CHUNK);
            let destination = &mut target[produced..produced + available];
            let mut output = ffi::ZSTD_outBuffer {
                dst: destination.as_mut_ptr().cast(),
                size: available,
                pos: 0,
            };
            let previous = input.pos;
            // SAFETY: The context is live and exclusive. Both buffers refer
            // to the stated source/destination slices and do not overlap.
            let status = unsafe {
                ffi::ZSTD_decompressStream(self.context.as_ptr(), &mut output, &mut input)
            };
            if let Some(error) = state.failure.take() {
                return Err(error);
            }
            // SAFETY: The query classifies a return status from this library.
            if unsafe { ffi::ZSTD_isError(status) } != 0 {
                // SAFETY: status is a reported error from the bundled ABI.
                let code = unsafe { ffi::ZSTD_getErrorCode(status) };
                let (kind, reason) = match code {
                    ffi::ZSTD_ErrorCode::ZSTD_error_checksum_wrong => (
                        ErrorKind::Malformed,
                        "ROOT Zstandard frame checksum mismatch",
                    ),
                    ffi::ZSTD_ErrorCode::ZSTD_error_frameParameter_windowTooLarge => (
                        ErrorKind::Unsupported,
                        "ROOT Zstandard window exceeds the bundled decoder limit",
                    ),
                    ffi::ZSTD_ErrorCode::ZSTD_error_memory_allocation => (
                        ErrorKind::Allocation,
                        "ROOT Zstandard decoder allocation failed",
                    ),
                    _ => (ErrorKind::Malformed, "invalid ROOT Zstandard frame"),
                };
                return Err(fail(kind, reason));
            }
            produced += output.pos;
            if status == 0 && input.pos == input.size && produced == target.len() {
                return Ok(());
            }
            if status == 0 || (input.pos == previous && output.pos == 0) {
                return Err(fail(
                    ErrorKind::Malformed,
                    "incomplete ROOT Zstandard frame or invalid extent",
                ));
            }
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: The context is valid and uniquely owned. Its allocator slot
        // remains live during this call and is released after native teardown.
        unsafe { ffi::ZSTD_freeDCtx(self.context.as_ptr()) };
    }
}
