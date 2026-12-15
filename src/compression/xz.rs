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
    check_version(block.offset)?;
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

fn check_version(offset: u64) -> Result<(), Error> {
    // SAFETY: This version query has no pointer arguments or side effects.
    if unsafe { ffi::lzma_version_number() } != NATIVE_VERSION {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "unqualified ROOT XZ library version",
            offset,
            0,
        ));
    }
    Ok(())
}

// A complete XZ stream per ROOT block. A larger dictionary cannot reference
// bytes in an earlier block and would only inflate the encoder's working set.
fn options(level: u8, block: usize) -> Result<ffi::lzma_options_lzma, Error> {
    // SAFETY: The pinned manual binding contains only pointers and integers.
    // The preset routine initializes the options used by the LZMA2 encoder.
    let mut options = unsafe { std::mem::zeroed::<ffi::lzma_options_lzma>() };
    // SAFETY: The options are live and exclusively borrowed.
    if unsafe { ffi::lzma_lzma_preset(&mut options, u32::from(level)) } != 0 {
        return Err(Error::codec(
            ErrorKind::Configuration,
            "unsupported ROOT XZ preset",
        ));
    }
    options.dict_size = options
        .dict_size
        .min(block.next_power_of_two().max(4096) as u32);
    Ok(options)
}

fn filters(options: &mut ffi::lzma_options_lzma) -> [ffi::lzma_filter; 2] {
    [
        ffi::lzma_filter {
            id: ffi::LZMA_FILTER_LZMA2,
            options: ptr::from_mut(options).cast(),
        },
        ffi::lzma_filter {
            id: ffi::LZMA_VLI_UNKNOWN,
            options: ptr::null_mut(),
        },
    ]
}

pub(super) fn encoder_size(level: u8, block: usize) -> Result<usize, Error> {
    check_version(0)?;
    let mut opts = options(level, block)?;
    let chain = filters(&mut opts);
    // SAFETY: The terminated filter chain and its options live for the query.
    let bytes = unsafe { ffi::lzma_raw_encoder_memusage(chain.as_ptr()) };
    // In addition to the raw encoder, allow space for one index record,
    // the stream bookkeeping and alignment between allocations.
    usize::try_from(bytes)
        .ok()
        .and_then(|n| n.checked_add(64 * 1024))
        .ok_or_else(|| Error::codec(ErrorKind::ResourceLimit, "ROOT XZ encoder bound overflow"))
}

// liblzma's single-call encoder allocates synchronously. Give it the already
// admitted workspace exclusively for one call. No file owner crosses threads.
struct Arena {
    next: *mut u8,
    remaining: usize,
}

extern "C" fn reserve(opaque: *mut c_void, count: usize, bytes: usize) -> *mut c_void {
    // SAFETY: encode supplies a live Arena to this synchronous callback.
    let arena = unsafe { &mut *opaque.cast::<Arena>() };
    let padding = arena.next.align_offset(16);
    let Some(used) = count
        .checked_mul(bytes)
        .and_then(|n| padding.checked_add(n.max(1)))
        .filter(|&n| n <= arena.remaining)
    else {
        return ptr::null_mut();
    };
    // SAFETY: Both offsets are within the unissued portion of the slice.
    // The bump pointer keeps all returned regions disjoint until teardown.
    let result = unsafe { arena.next.add(padding) };
    arena.next = unsafe { arena.next.add(used) };
    arena.remaining -= used;
    result.cast()
}

extern "C" fn retain_until_return(_: *mut c_void, _: *mut c_void) {}

pub(super) fn encode(
    level: u8,
    scratch: &mut [u8],
    input: &[u8],
    output: &mut [u8],
    offset: u64,
) -> Result<Option<usize>, Error> {
    let mut opts = options(level, input.len())?;
    let mut chain = filters(&mut opts);
    let mut arena = Arena {
        next: scratch.as_mut_ptr(),
        remaining: scratch.len(),
    };
    let callbacks = ffi::lzma_allocator {
        alloc: Some(reserve),
        free: Some(retain_until_return),
        opaque: ptr::from_mut(&mut arena).cast(),
    };
    let mut written = 0;
    // SAFETY: All callbacks, filter options and disjoint buffers live for
    // this synchronous call. The encoder retains no state on return.
    let status = unsafe {
        ffi::lzma_stream_buffer_encode(
            chain.as_mut_ptr(),
            ffi::LZMA_CHECK_CRC32,
            &callbacks,
            input.as_ptr(),
            input.len(),
            output.as_mut_ptr(),
            &mut written,
            output.len(),
        )
    };
    match status {
        ffi::LZMA_OK => Ok(Some(written)),
        ffi::LZMA_BUF_ERROR => Ok(None),
        ffi::LZMA_MEM_ERROR => Err(Error::new(
            ErrorKind::Configuration,
            "ROOT XZ encoder exceeded its admitted workspace",
            offset,
            scratch.len() as u64,
        )),
        _ => Err(Error::new(
            ErrorKind::Configuration,
            "ROOT XZ encoder did not complete a block",
            offset,
            input.len() as u64,
        )),
    }
}
