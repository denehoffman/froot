//! Independently owned zlib contexts for complete ROOT blocks.
use super::{DECODE_WORKSPACE, ENCODE_WORKSPACE};
use crate::{Error, ErrorKind};
use libdeflate_sys as ffi;
use std::alloc::{Layout, alloc, dealloc};
use std::ffi::c_void;
use std::ptr::NonNull;

// The pinned constructors each request one allocation and make no further
// allocations while processing blocks. The callbacks have no context argument.
// Pair them by the fixed layout reserved for that kind of context.
fn layout<const SIZE: usize>() -> Layout {
    Layout::from_size_align(SIZE, 64).expect("fixed zlib workspace layout")
}

unsafe extern "C" fn allocate<const SIZE: usize>(bytes: usize) -> *mut c_void {
    if bytes > SIZE {
        return std::ptr::null_mut();
    }
    // SAFETY: The layout is nonempty. libdeflate handles a null result.
    unsafe { alloc(layout::<SIZE>()).cast() }
}

unsafe extern "C" fn release<const SIZE: usize>(ptr: *mut c_void) {
    if !ptr.is_null() {
        // SAFETY: libdeflate returns the original pointer from allocate once.
        unsafe { dealloc(ptr.cast(), layout::<SIZE>()) }
    }
}

fn options<const SIZE: usize>() -> ffi::libdeflate_options {
    ffi::libdeflate_options {
        sizeof_options: size_of::<ffi::libdeflate_options>(),
        malloc_func: Some(allocate::<SIZE>),
        free_func: Some(release::<SIZE>),
    }
}

pub(in crate::compression) struct Encoder(NonNull<ffi::libdeflate_compressor>);

// SAFETY: Each worker owns a separate compressor. Moving it transfers
// ownership, and compression requires exclusive access to that instance.
unsafe impl Send for Encoder {}

impl Encoder {
    pub(super) fn new(level: u8) -> Result<Self, Error> {
        let options = options::<ENCODE_WORKSPACE>();
        // SAFETY: Construction consumes the options synchronously. The paired
        // callbacks remain valid for the entire lifetime of the compressor.
        let compressor = unsafe { ffi::libdeflate_alloc_compressor_ex(level.into(), &options) };
        NonNull::new(compressor).map(Self).ok_or_else(|| {
            Error::codec(
                ErrorKind::Allocation,
                "ROOT libdeflate encoder allocation failed",
            )
        })
    }

    pub(super) fn compress(&mut self, input: &[u8], output: &mut [u8]) -> Option<usize> {
        // SAFETY: The compressor is live and exclusive. The disjoint slices
        // remain valid during this synchronous call, which retains neither.
        let written = unsafe {
            ffi::libdeflate_zlib_compress(
                self.0.as_ptr(),
                input.as_ptr().cast(),
                input.len(),
                output.as_mut_ptr().cast(),
                output.len(),
            )
        };
        (written != 0).then_some(written)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: This is the sole owner of a successful allocation.
        unsafe { ffi::libdeflate_free_compressor(self.0.as_ptr()) }
    }
}

pub(super) struct Decoder(NonNull<ffi::libdeflate_decompressor>);

impl Decoder {
    pub(super) fn new(offset: u64) -> Result<Self, Error> {
        let options = options::<DECODE_WORKSPACE>();
        // SAFETY: The constructor copies the paired, static callbacks and
        // does not retain the options pointer.
        let decoder = unsafe { ffi::libdeflate_alloc_decompressor_ex(&options) };
        NonNull::new(decoder).map(Self).ok_or_else(|| {
            Error::new(
                ErrorKind::Allocation,
                "ROOT libdeflate decoder allocation failed",
                offset,
                DECODE_WORKSPACE as u64,
            )
        })
    }

    pub(super) fn decompress_exact(&mut self, input: &[u8], output: &mut [u8], raw: bool) -> bool {
        let mut consumed = 0;
        let mut written = 0;
        let decompress = if raw {
            ffi::libdeflate_deflate_decompress_ex
        } else {
            ffi::libdeflate_zlib_decompress_ex
        };
        // SAFETY: The live decoder is exclusively borrowed. Both slices are
        // disjoint and the lengths and result slots remain valid for the call.
        // Both entry points can accept trailing bytes. ZL also checks Adler-32.
        let status = unsafe {
            decompress(
                self.0.as_ptr(),
                input.as_ptr().cast(),
                input.len(),
                output.as_mut_ptr().cast(),
                output.len(),
                &mut consumed,
                &mut written,
            )
        };
        status == ffi::libdeflate_result_LIBDEFLATE_SUCCESS
            && consumed == input.len()
            && written == output.len()
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: This is the sole owner of a successful allocation.
        unsafe { ffi::libdeflate_free_decompressor(self.0.as_ptr()) }
    }
}
