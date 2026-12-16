//! A reusable, independently owned zlib encoder for complete ROOT blocks.
use super::ZLIB_WORKSPACE;
use crate::{Error, ErrorKind};
use libdeflate_sys as ffi;
use std::alloc::{Layout, alloc, dealloc};
use std::ffi::c_void;
use std::ptr::NonNull;

// The pinned library requests one aligned allocation at construction and
// makes no further allocations during compression. Its callbacks have no
// context argument. Both callbacks use the fixed layout reserved by the writer.
fn layout() -> Layout {
    Layout::from_size_align(ZLIB_WORKSPACE, 64).expect("fixed zlib workspace layout")
}

unsafe extern "C" fn allocate(bytes: usize) -> *mut c_void {
    if bytes > ZLIB_WORKSPACE {
        return std::ptr::null_mut();
    }
    // SAFETY: The layout is nonempty. libdeflate handles a null result.
    unsafe { alloc(layout()).cast() }
}

unsafe extern "C" fn release(ptr: *mut c_void) {
    if !ptr.is_null() {
        // SAFETY: libdeflate returns the original pointer from allocate once.
        unsafe { dealloc(ptr.cast(), layout()) }
    }
}

pub(super) struct Encoder(NonNull<ffi::libdeflate_compressor>);

// SAFETY: Each worker owns a separate compressor. Moving it transfers
// ownership, and compression requires exclusive access to that instance.
unsafe impl Send for Encoder {}

impl Encoder {
    pub(super) fn new(level: u8) -> Result<Self, Error> {
        let options = ffi::libdeflate_options {
            sizeof_options: size_of::<ffi::libdeflate_options>(),
            malloc_func: Some(allocate),
            free_func: Some(release),
        };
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
