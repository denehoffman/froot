use std::rc::Rc;

use crate::ErrorContext;
use crate::file::FileState;
use crate::raw::key::RawKey;

mod read;

/// Cheap metadata handle for an object stored in a ROOT file.
#[derive(Clone, Debug)]
pub struct Key {
    state: Rc<FileState>,
    file_version: u32,
    raw: RawKey,
    path: String,
}

impl Key {
    pub(crate) fn new(state: Rc<FileState>, file_version: u32, raw: RawKey, path: String) -> Self {
        Self {
            state,
            file_version,
            raw,
            path,
        }
    }

    /// Returns the canonical object path for this key within its directory.
    ///
    /// Nested directory entries use slash-separated paths such as
    /// `dir/sub/object`.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the local object name.
    #[must_use]
    pub fn name(&self) -> &str {
        self.raw.name()
    }

    /// Returns the object title stored in the key metadata.
    #[must_use]
    pub fn title(&self) -> &str {
        self.raw.title()
    }

    /// Returns the ROOT class name declared by the key.
    #[must_use]
    pub fn class_name(&self) -> &str {
        self.raw.class_name()
    }

    /// Returns the ROOT key cycle.
    #[must_use]
    pub fn cycle(&self) -> u16 {
        self.raw.cycle()
    }

    /// Returns the total on-disk size of the record, including key metadata.
    #[must_use]
    pub fn compressed_bytes(&self) -> u32 {
        self.raw.nbytes()
    }

    /// Returns the uncompressed object payload size declared by the key.
    #[must_use]
    pub fn uncompressed_bytes(&self) -> u32 {
        self.raw.objlen()
    }

    /// Returns the number of bytes occupied by the key metadata itself.
    #[must_use]
    pub fn key_len(&self) -> u16 {
        self.raw.key_len()
    }

    /// Returns the byte offset at which the full record begins in the file.
    #[must_use]
    pub fn seek_key(&self) -> u64 {
        self.raw.seek_key()
    }

    pub(crate) fn object_context(&self) -> ErrorContext {
        self.state
            .path_context()
            .with_object_path(self.path.clone())
            .with_class_name(self.raw.class_name().to_owned())
            .with_offset(self.raw.seek_key())
    }
}

impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{};{}", self.path(), self.cycle())
    }
}
