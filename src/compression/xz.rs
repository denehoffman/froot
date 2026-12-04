use super::{Block, native};
use crate::{CancellationToken, Error, ErrorKind, MemoryBudget, cancellation};
use lzma_sys as ffi;
use std::{ffi::c_void, ptr};

const NATIVE_VERSION: u32 = 50_080_042;
const STREAM_MAGIC: &[u8] = b"\xfd7zXZ\0";

extern "C" fn allocate(opaque: *mut c_void, count: usize, bytes: usize) -> *mut c_void {
    // SAFETY: Only liblzma's synchronous decoder calls this wrapper through
    // the allocator below, passing its live NativeAllocator slot unchanged.
    unsafe { native::allocate_items(opaque, count, bytes) }
}

extern "C" fn release(opaque: *mut c_void, address: *mut c_void) {
    // SAFETY: liblzma returns each live payload obtained through allocate once.
    unsafe { native::release(opaque, address) }
}

struct Stream<'a> {
    raw: ffi::lzma_stream,
    _allocator: &'a ffi::lzma_allocator,
}

impl<'a> Stream<'a> {
    fn new(allocator: &'a ffi::lzma_allocator) -> Self {
        // SAFETY: The audited manual binding contains pointers and integers.
        // All zeroes reproduce bundled liblzma's LZMA_STREAM_INIT, including
        // the reserved enum fields. The borrowed allocator outlives teardown.
        let mut raw = unsafe { std::mem::zeroed::<ffi::lzma_stream>() };
        raw.allocator = ptr::from_ref(allocator);
        Self {
            raw,
            _allocator: allocator,
        }
    }
}

impl Drop for Stream<'_> {
    fn drop(&mut self) {
        // SAFETY: liblzma allows ending the initialized stream after a decoder
        // initialization failure as well as after decoding. The callback
        // descriptor and owner state are both still live during teardown.
        unsafe { ffi::lzma_end(&mut self.raw) };
    }
}

pub(super) fn decode(
    block: Block<'_>,
    target: &mut [u8],
    budget: &MemoryBudget,
    token: Option<&CancellationToken>,
) -> Result<(), Error> {
    let fail = |kind, context| Error::new(kind, context, block.offset, block.body.len() as u64);
    if !block.body.starts_with(STREAM_MAGIC) {
        return Err(fail(ErrorKind::Malformed, "invalid ROOT XZ stream magic"));
    }
    // SAFETY: This version query has no pointer arguments or side effects.
    if unsafe { ffi::lzma_version_number() } != NATIVE_VERSION {
        return Err(fail(
            ErrorKind::Unsupported,
            "unqualified ROOT XZ library version",
        ));
    }
    let owner = native::Allocator::new(
        budget,
        block.offset,
        native::Contexts {
            workspace: "ROOT XZ native workspace",
            layout: "ROOT XZ native allocation layout exceeds capacity",
            allocation: "ROOT XZ native allocation failed",
        },
    )?;
    let callbacks = ffi::lzma_allocator {
        alloc: Some(allocate),
        free: Some(release),
        opaque: owner.opaque(),
    };
    let mut stream = Stream::new(&callbacks);
    // SAFETY: The stream is initialized with a live allocator. The flags ask
    // liblzma to report unusable integrity checks and decode one XZ stream.
    let status = unsafe {
        ffi::lzma_stream_decoder(
            &mut stream.raw,
            budget.snapshot().limit_bytes,
            ffi::LZMA_TELL_UNSUPPORTED_CHECK,
        )
    };
    if let Some(error) = owner.take_failure() {
        return Err(error);
    }
    if status != ffi::LZMA_OK {
        return Err(stream_error(&stream, status, &block));
    }

    stream.raw.next_in = block.body.as_ptr();
    stream.raw.avail_in = block.body.len();
    stream.raw.next_out = target.as_mut_ptr();
    stream.raw.avail_out = target.len();
    loop {
        cancellation::check(token, "decoding ROOT XZ stream", block.offset)?;
        let before = (stream.raw.avail_in, stream.raw.avail_out);
        // SAFETY: Both pointers refer to live, disjoint slices with the stated
        // capacities. The decoder is exclusively borrowed on this thread.
        // The input stays available through all calls with LZMA_FINISH.
        let status = unsafe { ffi::lzma_code(&mut stream.raw, ffi::LZMA_FINISH) };
        if let Some(error) = owner.take_failure() {
            return Err(error);
        }
        let remaining = (stream.raw.avail_in, stream.raw.avail_out);
        match status {
            ffi::LZMA_STREAM_END if remaining == (0, 0) => return Ok(()),
            ffi::LZMA_OK if remaining != before => continue,
            ffi::LZMA_STREAM_END | ffi::LZMA_OK | ffi::LZMA_BUF_ERROR => {
                return Err(fail(
                    ErrorKind::Malformed,
                    "incomplete ROOT XZ stream or invalid extent",
                ));
            }
            _ => return Err(stream_error(&stream, status, &block)),
        }
    }
}

fn stream_error(stream: &Stream<'_>, status: ffi::lzma_ret, block: &Block<'_>) -> Error {
    let (kind, context) = match status {
        ffi::LZMA_MEMLIMIT_ERROR => {
            // SAFETY: The live stream reported a memory-limit error. liblzma
            // exposes the required decoder capacity through this query.
            let needed = unsafe { ffi::lzma_memusage(&stream.raw) };
            return Error::new(
                ErrorKind::ResourceLimit,
                "ROOT XZ decoder memory limit",
                block.offset,
                needed,
            );
        }
        ffi::LZMA_MEM_ERROR => (ErrorKind::Allocation, "ROOT XZ decoder allocation failed"),
        ffi::LZMA_UNSUPPORTED_CHECK => (
            ErrorKind::Unsupported,
            "unsupported ROOT XZ integrity check",
        ),
        ffi::LZMA_OPTIONS_ERROR => (ErrorKind::Unsupported, "unsupported ROOT XZ stream options"),
        ffi::LZMA_PROG_ERROR => (ErrorKind::Configuration, "invalid ROOT XZ decoder state"),
        _ => (
            ErrorKind::Malformed,
            "invalid ROOT XZ stream or integrity check",
        ),
    };
    Error::new(kind, context, block.offset, block.body.len() as u64)
}
