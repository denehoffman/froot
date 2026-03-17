use std::path::Path;

use crate::codec::{
    RootKeyedObjectDecoder, RootKeyedObjectEncoder, RootObjectDecoder, RootObjectEncoder,
    RootRegistry,
};
use crate::object::ToRootObject;
use crate::streamer::StreamerInfo;
use crate::writer::{PendingWriter, RootBuildable};
use crate::{Error, ErrorContext, Result};

use super::File;

impl File {
    /// Creates a new empty ROOT file at a local filesystem path.
    ///
    /// This initial writer constructor creates or truncates the target path
    /// and defers final serialization until [`File::close`] or drop.
    ///
    /// Read APIs still work before `close()`: if they are used, `froot`
    /// finalizes the pending empty file image lazily and continues through the
    /// normal read path.
    ///
    /// ```no_run
    /// let file = froot::File::create("out.root")?;
    /// # let _ = file;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn create(path: impl AsRef<Path>) -> Result<Self> {
        Self::create_with_registry(path, RootRegistry::new())
    }

    /// Creates a new empty ROOT file using a shared user extension registry.
    pub fn create_with_registry(path: impl AsRef<Path>, registry: RootRegistry) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .map_err(|source| {
                Error::io(source, ErrorContext::default().with_file_path(path.clone()))
            })?;

        Ok(Self {
            path: Some(path.clone()),
            state: std::cell::RefCell::new(None),
            header: std::cell::RefCell::new(None),
            pending_writer: std::cell::RefCell::new(Some(PendingWriter::new(
                path,
                registry.clone(),
            ))),
            registry,
            is_closed: std::cell::Cell::new(false),
        })
    }

    /// Starts a streaming writer for a keyed ROOT type at the file root.
    pub fn writer<T>(&mut self, path: &str) -> Result<<T as RootBuildable>::FileWriter<'_>>
    where
        T: RootBuildable,
    {
        T::create_file_writer(self, path)
    }

    /// Writes one top-level payload-backed ROOT object in a file created with
    /// [`File::create`].
    ///
    /// The value is converted through [`crate::ToRootObject`]. Any type that
    /// implements [`crate::ToDynamicObject`] can be written directly, and the
    /// shared collection wrappers like [`crate::ObjStringObject`] and
    /// [`crate::MapObject`] also implement it directly.
    pub fn write<T>(&mut self, path: &str, value: &T) -> Result<()>
    where
        T: ToRootObject,
    {
        if self.pending_writer.borrow().is_none() {
            return Err(Error::Unsupported {
                kind: crate::UnsupportedKind::Feature {
                    name: "object writing requires File::create(path) before finalization",
                },
                context: Box::new(self.path_context()),
            });
        }

        self.pending_writer
            .borrow_mut()
            .as_mut()
            .expect("object writing requires a pending file writer")
            .write(path, value)
    }

    /// Registers one user-supplied class schema for later reads and writes.
    pub fn register_streamer(&self, streamer: StreamerInfo) {
        self.registry.register_streamer(streamer);
    }

    /// Registers several user-supplied class schemas.
    pub fn register_streamers<I>(&self, streamers: I)
    where
        I: IntoIterator<Item = StreamerInfo>,
    {
        for streamer in streamers {
            self.register_streamer(streamer);
        }
    }

    /// Registers one user-supplied custom object decoder.
    pub fn register_decoder<D>(&self, decoder: D)
    where
        D: RootObjectDecoder + 'static,
    {
        self.registry.register_decoder(decoder);
    }

    /// Registers one user-supplied custom object encoder.
    pub fn register_encoder<E>(&self, encoder: E)
    where
        E: RootObjectEncoder + 'static,
    {
        self.registry.register_encoder(encoder);
    }

    /// Registers one user-supplied keyed payload decoder.
    pub fn register_keyed_decoder<D>(&self, decoder: D)
    where
        D: RootKeyedObjectDecoder + 'static,
    {
        self.registry.register_keyed_decoder(decoder);
    }

    /// Registers one user-supplied keyed payload encoder.
    pub fn register_keyed_encoder<E>(&self, encoder: E)
    where
        E: RootKeyedObjectEncoder + 'static,
    {
        self.registry.register_keyed_encoder(encoder);
    }

    /// Closes the file handle.
    ///
    /// For files opened through [`File::create`], `close()` finalizes the
    /// pending file image and surfaces any serialization or I/O error
    /// deterministically. Dropping the handle performs the same work
    /// best-effort.
    ///
    /// ```no_run
    /// let file = froot::File::create("out.root")?;
    /// file.close()?;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn close(self) -> Result<()> {
        self.finish_impl()
    }
}
