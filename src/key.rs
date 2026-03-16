use std::rc::Rc;

use crate::file::FileState;
use crate::object::FromRootObject;
use crate::object::Object;
use crate::raw::key::RawKey;
use crate::root_object::decode_keyed_object;
use crate::{ErrorContext, Result};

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

    /// Reads and converts the object referenced by this key.
    ///
    /// The requested type `T` is produced through [`crate::FromRootObject`].
    /// Built-in ROOT wrappers such as [`crate::Tree`], [`crate::Directory`],
    /// [`crate::Object`], and the collection wrapper types implement that
    /// conversion directly. Any type that implements
    /// [`crate::FromDynamicObject`] can also be read directly from a dynamic
    /// top-level object.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let object = file.key("name")?.get::<froot::Object>()?;
    /// # let _ = object;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn get<T>(&self) -> Result<T>
    where
        T: FromRootObject,
    {
        let context = self.object_context();
        let object = decode_keyed_object(
            Rc::clone(&self.state),
            self.file_version,
            &self.raw,
            &self.path,
            context.clone(),
        )
        .map_err(|error| error.with_context(context))?;
        T::from_root_object(object)
    }

    /// Reads and decodes the referenced key as a generic [`crate::Object`].
    ///
    /// This is shorthand for [`Key::get`] with `T = crate::Object`.
    pub fn read(&self) -> Result<Object> {
        self.get()
    }

    fn object_context(&self) -> ErrorContext {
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
