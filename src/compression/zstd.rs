use super::{Block, native};
use crate::{CancellationToken, Error, ErrorKind, MemoryBudget, cancellation};
use std::ptr::NonNull;
use zstd_sys as ffi;

const NATIVE_VERSION: u32 = 10507;
const OUTPUT_CHUNK: usize = 128 * 1024;
const FRAME_MAGIC: &[u8] = &[0x28, 0xb5, 0x2f, 0xfd];

pub(super) struct Decoder {
    context: NonNull<ffi::ZSTD_DCtx>,
    allocator: native::Allocator,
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
        let allocator = native::Allocator::new(
            budget,
            offset,
            native::Contexts {
                workspace: "ROOT Zstandard native workspace",
                layout: "ROOT Zstandard native allocation layout exceeds capacity",
                allocation: "ROOT Zstandard native allocation failed",
            },
        )?;
        let memory = ffi::ZSTD_customMem {
            customAlloc: Some(native::allocate),
            customFree: Some(native::release),
            opaque: allocator.opaque(),
        };
        // SAFETY: Both callbacks are provided, never unwind, and refer to a
        // stable state that outlives the entire context and all its allocations.
        let context = unsafe { ffi::ZSTD_createDCtx_advanced(memory) };
        let context = NonNull::new(context).ok_or_else(|| {
            allocator.take_failure().unwrap_or_else(|| {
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

    pub(super) fn decode(
        &mut self,
        block: Block<'_>,
        target: &mut [u8],
        token: Option<&CancellationToken>,
    ) -> Result<(), Error> {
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
        self.allocator.set_offset(block.offset);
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
            cancellation::check(token, "decoding ROOT Zstandard stream", block.offset)?;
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
            if let Some(error) = self.allocator.take_failure() {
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
