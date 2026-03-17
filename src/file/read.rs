use std::io::{Read, Seek};
use std::path::Path;

use crate::codec::RootRegistry;
use crate::directory::Directory;
use crate::key::Key;
use crate::object::FromRootObject;
use crate::raw::file::{DEFAULT_FILE_VERSION, FileHeader, read_root_directory_header};
use crate::source::Source;
use crate::streamer::StreamerInfo;
use crate::support::ClassSupport;
use crate::{Error, Result};

use super::{File, collect_directory_keys, parse_key_path};

impl File {
    /// Opens a ROOT file from a local filesystem path.
    ///
    /// This is the preferred full-capability constructor. In addition to the
    /// sequential read APIs, path-backed files support deferred batch planning
    /// and feature-gated parallel reads that reopen the file as needed.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_registry(path, RootRegistry::new())
    }

    /// Opens a ROOT file from a local filesystem path using a shared registry.
    pub fn open_with_registry(path: impl AsRef<Path>, registry: RootRegistry) -> Result<Self> {
        let source = Source::open(path.as_ref())?;
        Self::from_source(source, registry)
    }

    /// Opens a ROOT file from an existing `Read + Seek` handle.
    ///
    /// This is the lower-capability constructor for callers that manage their
    /// own I/O.
    ///
    /// Reader-backed files support the same sequential metadata lookup,
    /// branch iteration, selections, typed rows, and bounded-memory batches
    /// as path-backed files. Features that require reopening the source by
    /// path are not available from this constructor. In the current API that
    /// includes [`crate::Selection::plan_batches`] and, when the `rayon`
    /// feature is enabled, [`crate::Selection::par_batches`],
    /// [`crate::Branch::par_iter`], and [`crate::Branch::par_iter_jagged`].
    ///
    /// ```no_run
    /// let reader = std::fs::File::open("data.root")?;
    /// let file = froot::File::from_reader(reader)?;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn from_reader<R>(reader: R) -> Result<Self>
    where
        R: Read + Seek + 'static,
    {
        Self::from_reader_with_registry(reader, RootRegistry::new())
    }

    /// Opens a ROOT file from an existing `Read + Seek` handle using a shared registry.
    pub fn from_reader_with_registry<R>(reader: R, registry: RootRegistry) -> Result<Self>
    where
        R: Read + Seek + 'static,
    {
        Self::from_source(Source::from_reader(reader), registry)
    }

    /// Returns the backing local path when the file was opened with
    /// [`File::open`].
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Returns the shared user extension registry attached to this file.
    #[must_use]
    pub fn registry(&self) -> RootRegistry {
        self.registry.clone()
    }

    /// Returns the parsed ROOT file format version.
    #[must_use]
    pub fn format_version(&self) -> u32 {
        self.header
            .borrow()
            .as_ref()
            .map_or(DEFAULT_FILE_VERSION, FileHeader::version)
    }

    /// Returns metadata for the root directory.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let root = file.root_dir()?;
    /// # let _ = root;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn root_dir(&self) -> Result<Directory> {
        let (state, header) = self.read_state()?;
        let directory = {
            let mut source = state.source.borrow_mut();
            let path_context = state.path_context();
            read_root_directory_header(source.reader_mut(), &header)
                .map_err(|error| error.with_context(path_context))?
        };

        Ok(Directory::root(state, header.version(), directory))
    }

    /// Returns metadata for one directory by canonical path.
    ///
    /// Empty paths and `/` return the root directory.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let dir = file.directory("dir/sub")?;
    /// # let _ = dir;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn directory(&self, path: &str) -> Result<Directory> {
        let lookup_path = path.trim_matches('/');
        if lookup_path.is_empty() {
            return self.root_dir();
        }

        self.root_dir()?.directory(lookup_path)
    }

    /// Returns metadata for the keys stored in the file.
    ///
    /// The returned values are cheap metadata handles. This method does not
    /// decode object payloads. Nested directory entries are included using
    /// canonical slash-separated paths.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// for key in file.keys()? {
    ///     println!("{};{} {}", key.path(), key.cycle(), key.class_name());
    /// }
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn keys(&self) -> Result<Vec<Key>> {
        let (state, header) = self.read_state()?;
        let mut source = state.source.borrow_mut();
        let path_context = state.path_context();

        let directory = read_root_directory_header(source.reader_mut(), &header)
            .map_err(|error| error.with_context(path_context.clone()))?;
        let keys = collect_directory_keys(source.reader_mut(), &state, &header, &directory, None)
            .map_err(|error| error.with_context(path_context))?;
        Ok(keys)
    }

    /// Returns parsed `TStreamerInfo` metadata from the file header.
    ///
    /// The returned list is metadata-only: it reflects the class schemas the
    /// file advertises, but it does not imply that `froot` can fully decode or
    /// encode every listed class. Results are sorted by class name and version.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// for streamer in file.streamers()? {
    ///     println!("{} v{}", streamer.class_name(), streamer.version());
    /// }
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn streamers(&self) -> Result<Vec<StreamerInfo>> {
        let (state, _) = self.read_state()?;
        Ok(StreamerInfo::from_registry(
            state.streamer_registry()?.as_ref(),
        ))
    }

    /// Returns file-local class support metadata derived from `TStreamerInfo`.
    ///
    /// This complements [`File::streamers`]: it reports whether each class
    /// version advertised by the file is handled through a built-in decoder,
    /// the current dynamic schema-driven decoder, or neither.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// for support in file.class_support()? {
    ///     println!(
    ///         "{} v{} {:?}",
    ///         support.class_name(),
    ///         support.version(),
    ///         support.mode(),
    ///     );
    /// }
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn class_support(&self) -> Result<Vec<ClassSupport>> {
        let (state, _) = self.read_state()?;
        Ok(ClassSupport::from_registry(
            state.streamer_registry()?.as_ref(),
            |class_name, version| {
                let decoder_versions = state.user_decoder_versions(class_name);
                (decoder_versions.contains(&version), decoder_versions)
            },
        ))
    }

    /// Returns metadata for a single key by canonical path.
    ///
    /// By default, lookup returns the newest cycle for a matching key path.
    /// An explicit cycle can be requested with `name;cycle` on the leaf,
    /// including nested paths such as `dir/sub/object;2`.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    ///
    /// let latest = file.key("Events")?;
    /// let nested = file.key("dir/sub/object")?;
    /// let first = file.key("Events;1")?;
    /// # let _ = (latest, first);
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn key(&self, path: &str) -> Result<Key> {
        let (lookup_path, cycle) = parse_key_path(path);
        let keys = self.keys()?;

        let key = if let Some(cycle) = cycle {
            keys.into_iter()
                .find(|key| key.path() == lookup_path && key.cycle() == cycle)
        } else {
            keys.into_iter().find(|key| key.path() == lookup_path)
        };

        key.ok_or_else(|| Error::MissingPath {
            path: path.to_owned(),
            context: Box::new(self.lookup_context(path)),
        })
    }

    /// Reads one keyed object by canonical path and converts it into `T`.
    ///
    /// The requested type `T` is produced through [`crate::FromRootObject`].
    /// Built-in ROOT wrappers such as [`crate::Tree`], [`crate::Directory`],
    /// [`crate::Object`], and the collection wrappers implement it directly.
    /// Any type that implements [`crate::FromDynamicObject`] can also be read
    /// directly from a dynamic top-level object.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let object = file.read::<froot::Object>("name")?;
    /// # let _ = object;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn read<T>(&self, path: &str) -> Result<T>
    where
        T: FromRootObject,
    {
        self.key(path)?.read()
    }
}
