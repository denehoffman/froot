use std::cell::{Cell, RefCell};
use std::fmt;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::codec::{RootObjectDecoder, RootObjectEncoder};
use crate::directory::Directory;
use crate::dynamic::ToDynamicObject;
use crate::key::Key;
use crate::object::Object;
use crate::raw::file::{
    DEFAULT_FILE_VERSION, DirectoryHeader, FileHeader, read_directory_header,
    read_root_directory_header,
};
use crate::raw::key::{read_key_record, read_keys_list, read_object_payload};
use crate::rootio::streamer::StreamerRegistry;
use crate::source::Source;
use crate::streamer::StreamerInfo;
use crate::support::ClassSupport;
use crate::tree::Tree;
use crate::writer::{DirectoryWriter, PendingWriter, TreeWriter};
use crate::{Error, ErrorContext, FormatErrorKind, Result};

/// Opened ROOT file handle.
///
/// The initial implementation validates the file header and stores the source
/// for later key and object decoding. Higher-level directory, key, and tree
/// APIs will build on top of this type.
///
/// `File::open(path)` is the preferred full-capability constructor. It enables
/// sequential reads together with path-backed features that reopen the file for
/// deferred or parallel work, such as [`crate::Selection::plan_batches`],
/// [`crate::Selection::par_batches`], [`crate::Branch::par_iter`], and
/// [`crate::Branch::par_iter_jagged`].
///
/// `File::from_reader(reader)` supports the same sequential metadata, branch,
/// selection, row, and bounded-memory batch APIs, but it does not expose
/// features that require reopening the underlying source by path.
pub struct File {
    path: Option<PathBuf>,
    state: RefCell<Option<Rc<FileState>>>,
    header: RefCell<Option<FileHeader>>,
    pending_writer: RefCell<Option<PendingWriter>>,
    user_streamers: Rc<RefCell<StreamerRegistry>>,
    user_decoders: Rc<RefCell<Vec<Rc<dyn RootObjectDecoder>>>>,
    user_encoders: Rc<RefCell<Vec<Rc<dyn RootObjectEncoder>>>>,
    is_closed: Cell<bool>,
}

pub(crate) struct FileState {
    pub(crate) path: Option<PathBuf>,
    pub(crate) source: RefCell<Source>,
    streamer_record: Option<(u64, u32)>,
    file_streamer_registry: RefCell<Option<Rc<StreamerRegistry>>>,
    user_streamers: Rc<RefCell<StreamerRegistry>>,
    user_decoders: Rc<RefCell<Vec<Rc<dyn RootObjectDecoder>>>>,
}

impl fmt::Debug for FileState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FileState")
            .field("path", &self.path)
            .field("streamer_record", &self.streamer_record)
            .field(
                "has_cached_streamers",
                &self.file_streamer_registry.borrow().is_some(),
            )
            .field("user_streamer_count", &self.user_streamers.borrow().len())
            .field("user_decoder_count", &self.user_decoders.borrow().len())
            .finish_non_exhaustive()
    }
}

impl FileState {
    pub(crate) fn open(path: PathBuf) -> Result<Rc<Self>> {
        let source = Source::open(path.as_path())?;
        let (state, _header) = File::open_reader_state(
            source,
            Rc::new(RefCell::new(StreamerRegistry::default())),
            Rc::new(RefCell::new(Vec::new())),
        )?;
        Ok(state)
    }

    pub(crate) fn path_context(&self) -> ErrorContext {
        self.path
            .clone()
            .map(|path| ErrorContext::default().with_file_path(path))
            .unwrap_or_default()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn streamer_registry(&self) -> Result<Rc<StreamerRegistry>> {
        let file_registry = if let Some(registry) = self.file_streamer_registry.borrow().as_ref() {
            Rc::clone(registry)
        } else {
            let registry = if let Some((seek_info, nbytes_info)) = self.streamer_record {
                let mut source = self.source.borrow_mut();
                let key = read_key_record(source.reader_mut(), seek_info, nbytes_info)
                    .map_err(|error| error.with_context(self.path_context()))?;
                let payload = read_object_payload(source.reader_mut(), &key)
                    .map_err(|error| error.with_context(self.path_context()))?;

                crate::rootio::streamer::decode_streamer_registry(
                    &payload,
                    key.payload_offset(),
                    u32::from(key.key_len()),
                )
                .map_err(|error| error.with_context(self.path_context()))?
            } else {
                StreamerRegistry::default()
            };

            let registry = Rc::new(registry);
            *self.file_streamer_registry.borrow_mut() = Some(Rc::clone(&registry));
            registry
        };

        let mut merged = file_registry.as_ref().clone();
        merged.extend_from(&self.user_streamers.borrow());
        Ok(Rc::new(merged))
    }

    pub(crate) fn streamer_versions(&self, class_name: &str) -> Option<Vec<i16>> {
        self.streamer_registry().ok()?.versions(class_name)
    }

    pub(crate) fn user_decoder(
        &self,
        class_name: &str,
        class_version: i16,
    ) -> Option<Rc<dyn RootObjectDecoder>> {
        self.user_decoders
            .borrow()
            .iter()
            .find(|decoder| {
                decoder.class_name() == class_name && decoder.class_version() == class_version
            })
            .cloned()
    }

    pub(crate) fn user_decoder_for_versions(
        &self,
        class_name: &str,
        versions: &[i16],
    ) -> Option<(i16, Rc<dyn RootObjectDecoder>)> {
        versions.iter().find_map(|version| {
            self.user_decoder(class_name, *version)
                .map(|decoder| (*version, decoder))
        })
    }

    pub(crate) fn user_decoder_versions(&self, class_name: &str) -> Vec<i16> {
        let mut versions: Vec<_> = self
            .user_decoders
            .borrow()
            .iter()
            .filter(|decoder| decoder.class_name() == class_name)
            .map(|decoder| decoder.class_version())
            .collect();
        versions.sort_unstable();
        versions.dedup();
        versions
    }
}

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
        let path = path.as_ref().to_path_buf();
        let user_streamers = Rc::new(RefCell::new(StreamerRegistry::default()));
        let user_decoders = Rc::new(RefCell::new(Vec::new()));
        let user_encoders = Rc::new(RefCell::new(Vec::new()));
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
            state: RefCell::new(None),
            header: RefCell::new(None),
            pending_writer: RefCell::new(Some(PendingWriter::new(
                path,
                Rc::clone(&user_streamers),
                Rc::clone(&user_encoders),
            ))),
            user_streamers,
            user_decoders,
            user_encoders,
            is_closed: Cell::new(false),
        })
    }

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
        let source = Source::open(path.as_ref())?;
        Self::from_source(source)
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
        Self::from_source(Source::from_reader(reader))
    }

    /// Returns the backing local path when the file was opened with
    /// [`File::open`].
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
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

    /// Reads one object by canonical path.
    ///
    /// This is a convenience wrapper over [`File::key`] followed by
    /// [`crate::Key::read`].
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let object = file.object("name")?;
    /// # let _ = object;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn object(&self, path: &str) -> Result<Object> {
        self.key(path)?.read()
    }

    /// Reads the initial `TTree` surface stored at the given key path.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.tree("Events")?;
    /// # let _ = tree;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn tree(&self, path: &str) -> Result<Tree> {
        self.key(path)?.read_tree()
    }

    /// Starts writing one top-level `TTree` in a file created with
    /// [`File::create`].
    ///
    /// The initial writer surface is schema-first: callers declare branches on
    /// the returned [`crate::TreeWriter`] and then write entries in branch
    /// order.
    pub fn create_tree<'a>(&'a mut self, name: &str) -> Result<TreeWriter<'a>> {
        if self.pending_writer.borrow().is_none() {
            return Err(Error::Unsupported {
                kind: crate::UnsupportedKind::Feature {
                    name: "tree writing requires File::create(path) before finalization",
                },
                context: Box::new(self.path_context()),
            });
        }

        TreeWriter::new(self.pending_writer.borrow_mut(), name)
    }

    /// Starts writing one top-level subdirectory in a file created with
    /// [`File::create`].
    ///
    /// The returned [`crate::DirectoryWriter`] can write the same currently
    /// supported content as the file root: one flat primitive tree and/or
    /// schema-described objects. Nested writable directories are still out of
    /// scope in this first slice.
    pub fn create_directory<'a>(
        &'a mut self,
        name: &str,
        title: &str,
    ) -> Result<DirectoryWriter<'a>> {
        if self.pending_writer.borrow().is_none() {
            return Err(Error::Unsupported {
                kind: crate::UnsupportedKind::Feature {
                    name: "directory writing requires File::create(path) before finalization",
                },
                context: Box::new(self.path_context()),
            });
        }

        DirectoryWriter::new(&self.pending_writer, name, title)
    }

    /// Writes one top-level schema-described object in a file created with
    /// [`File::create`].
    ///
    /// This initial object writer surface supports one top-level object at the
    /// file root. The object value is first converted into an in-memory
    /// [`crate::DynamicObject`] through [`crate::ToDynamicObject`], and the
    /// pending file image is finalized on [`File::close`] or drop.
    pub fn write_object<T>(&mut self, value: &T) -> Result<()>
    where
        T: ToDynamicObject,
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
            .write_object(value)
    }

    /// Writes one top-level supported ROOT object in a file created with
    /// [`File::create`].
    ///
    /// This currently supports schema-described dynamic objects plus the
    /// shared collection wrappers `TObjString`, `TObjArray`, `TList`, and
    /// `TMap`.
    pub fn write_root_object(&mut self, value: &Object) -> Result<()> {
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
            .write_root_object(value)
    }

    /// Registers one user-supplied class schema for later reads and writes.
    pub fn register_streamer(&self, streamer: StreamerInfo) {
        self.user_streamers
            .borrow_mut()
            .register_schema(streamer.into_schema());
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
        self.user_decoders.borrow_mut().push(Rc::new(decoder));
    }

    /// Registers one user-supplied custom object encoder.
    pub fn register_encoder<E>(&self, encoder: E)
    where
        E: RootObjectEncoder + 'static,
    {
        self.user_encoders.borrow_mut().push(Rc::new(encoder));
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

    fn from_source(source: Source) -> Result<Self> {
        let path = source.path().map(Path::to_path_buf);
        let user_streamers = Rc::new(RefCell::new(StreamerRegistry::default()));
        let user_decoders = Rc::new(RefCell::new(Vec::new()));
        let user_encoders = Rc::new(RefCell::new(Vec::new()));
        let (state, header) = Self::open_reader_state(
            source,
            Rc::clone(&user_streamers),
            Rc::clone(&user_decoders),
        )?;

        Ok(Self {
            path,
            state: RefCell::new(Some(state)),
            header: RefCell::new(Some(header)),
            pending_writer: RefCell::new(None),
            user_streamers,
            user_decoders,
            user_encoders,
            is_closed: Cell::new(false),
        })
    }

    fn lookup_context(&self, path: &str) -> ErrorContext {
        let mut context = self.path_context();
        context.object_path = Some(path.to_owned());
        context
    }

    fn finish_impl(&self) -> Result<()> {
        if self.is_closed.get() {
            return Ok(());
        }

        self.realize_pending_writer()?;
        self.is_closed.set(true);
        Ok(())
    }

    fn read_state(&self) -> Result<(Rc<FileState>, FileHeader)> {
        self.realize_pending_writer()?;

        let state = self
            .state
            .borrow()
            .as_ref()
            .cloned()
            .expect("read state must exist after finalization");
        let header = self
            .header
            .borrow()
            .as_ref()
            .cloned()
            .expect("file header must exist after finalization");

        Ok((state, header))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn streamer_registry(&self) -> Result<StreamerRegistry> {
        let (state, _) = self.read_state()?;
        Ok(state.streamer_registry()?.as_ref().clone())
    }

    fn realize_pending_writer(&self) -> Result<()> {
        let Some(pending_writer) = self.pending_writer.borrow_mut().take() else {
            return Ok(());
        };

        pending_writer.finalize()?;
        let source = Source::open(pending_writer.path())?;
        let (state, header) = Self::open_reader_state(
            source,
            Rc::clone(&self.user_streamers),
            Rc::clone(&self.user_decoders),
        )?;
        *self.state.borrow_mut() = Some(state);
        *self.header.borrow_mut() = Some(header);
        Ok(())
    }

    fn open_reader_state(
        mut source: Source,
        user_streamers: Rc<RefCell<StreamerRegistry>>,
        user_decoders: Rc<RefCell<Vec<Rc<dyn RootObjectDecoder>>>>,
    ) -> Result<(Rc<FileState>, FileHeader)> {
        let path = source.path().map(Path::to_path_buf);
        let path_context = path
            .clone()
            .map(|path| ErrorContext::default().with_file_path(path))
            .unwrap_or_default();

        let header = FileHeader::read_from(source.reader_mut())
            .map_err(|error| error.with_context(path_context.clone()))?;

        validate_file_length(source.reader_mut(), &header)
            .map_err(|error| error.with_context(path_context))?;

        let state = Rc::new(FileState {
            path,
            source: RefCell::new(source),
            streamer_record: if header.seek_info() != 0 && header.nbytes_info() != 0 {
                Some((header.seek_info(), header.nbytes_info()))
            } else {
                None
            },
            file_streamer_registry: RefCell::new(None),
            user_streamers,
            user_decoders,
        });

        Ok((state, header))
    }

    fn path_context(&self) -> ErrorContext {
        self.path
            .clone()
            .map(|path| ErrorContext::default().with_file_path(path))
            .unwrap_or_default()
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = self.finish_impl();
    }
}

impl fmt::Debug for File {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("File")
            .field("path", &self.path())
            .field("format_version", &self.format_version())
            .finish_non_exhaustive()
    }
}

impl fmt::Display for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(path) = self.path() {
            write!(f, "{}", path.display())
        } else {
            write!(f, "ROOT File (from reader)")
        }
    }
}

fn validate_file_length<R>(reader: &mut R, header: &FileHeader) -> Result<()>
where
    R: Read + Seek + ?Sized,
{
    let file_size = reader
        .seek(SeekFrom::End(0))
        .map_err(|source| Error::io(source, ErrorContext::default()))?;

    if file_size < u64::from(header.begin()) {
        return Err(Error::format(
            FormatErrorKind::Truncated {
                section: "file contents",
            },
            ErrorContext::default().with_offset(file_size),
        ));
    }

    if header.end() > file_size {
        return Err(Error::format(
            FormatErrorKind::Truncated {
                section: "file contents",
            },
            ErrorContext::default().with_offset(header.end()),
        ));
    }

    reader
        .seek(SeekFrom::Start(0))
        .map_err(|source| Error::io(source, ErrorContext::default()))?;

    Ok(())
}

pub(crate) fn parse_key_path(path: &str) -> (&str, Option<u16>) {
    match path.rsplit_once(';') {
        Some((name, cycle)) if !name.is_empty() => match cycle.parse::<u16>() {
            Ok(cycle) => (name, Some(cycle)),
            Err(_) => (path, None),
        },
        _ => (path, None),
    }
}

fn collect_directory_keys<R>(
    reader: &mut R,
    state: &Rc<FileState>,
    file_header: &FileHeader,
    directory: &DirectoryHeader,
    parent_path: Option<&str>,
) -> Result<Vec<Key>>
where
    R: Read + Seek + ?Sized,
{
    let raw_keys = read_keys_list(reader, directory)?;
    let mut keys = Vec::new();

    for raw_key in raw_keys {
        let path = join_key_path(parent_path, raw_key.name());
        let is_directory = raw_key.class_name() == "TDirectoryFile";
        keys.push(Key::new(
            Rc::clone(state),
            file_header.version(),
            raw_key.clone(),
            path.clone(),
        ));

        if is_directory {
            let directory = read_directory_header(
                reader,
                raw_key.seek_key(),
                u32::from(raw_key.key_len()),
                file_header.version(),
                "directory record",
            )?;
            keys.extend(collect_directory_keys(
                reader,
                state,
                file_header,
                &directory,
                Some(&path),
            )?);
        }
    }

    Ok(keys)
}

pub(crate) fn join_key_path(parent_path: Option<&str>, name: &str) -> String {
    match parent_path {
        Some(parent) if !parent.is_empty() => format!("{parent}/{name}"),
        _ => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::File;
    use crate::rootio::streamer::StreamerElementSchemaKind;

    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

    fn fixture_path(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("data")
            .join(name)
    }

    fn output_path(stem: &str) -> PathBuf {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-output");
        fs::create_dir_all(&directory).unwrap();

        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        directory.join(format!("{stem}-{}-{id}.root", std::process::id()))
    }

    fn remove_if_exists(path: &Path) {
        if path.exists() {
            fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn reads_root_generated_streamer_registry() {
        let file = File::open(fixture_path("flat_primitives.root")).unwrap();
        let registry = file.streamer_registry().unwrap();

        assert!(!registry.is_empty());
        assert!(registry.len() >= 10);

        let tree = registry.get_exact("TTree", 20).unwrap();
        assert_eq!(tree.class_name(), "TTree");
        assert_eq!(tree.version(), 20);
        assert_eq!(tree.checksum(), 1_919_213_695);
        assert_eq!(tree.elements()[0].class_name(), "TStreamerBase");
        assert_eq!(tree.elements()[0].name(), "TNamed");
        assert_eq!(
            tree.elements()[0].title(),
            "The basis for a named object (name, title)"
        );
        assert_eq!(tree.elements()[0].type_code(), 67);
        assert_eq!(tree.elements()[0].type_name(), "BASE");
        assert!(matches!(
            tree.elements()[0].kind(),
            StreamerElementSchemaKind::Base { base_version: 1 }
        ));

        let tio = registry.get_exact("ROOT::TIOFeatures", 1).unwrap();
        assert_eq!(tio.elements().len(), 1);
        assert_eq!(tio.elements()[0].name(), "fIOBits");
    }

    #[test]
    fn reads_writer_generated_streamer_registry() {
        let path = output_path("streamers-write");
        remove_if_exists(&path);

        let mut file = File::create(&path).unwrap();
        {
            let mut tree = file.create_tree("Events").unwrap();
            tree.branch::<i32>("run").unwrap();
            tree.branch::<f64>("px").unwrap();
            tree.write_entry((&1_i32, &1.5_f64)).unwrap();
        }
        file.close().unwrap();

        let reopened = File::open(&path).unwrap();
        let registry = reopened.streamer_registry().unwrap();

        assert!(registry.get_exact("TTree", 20).is_some());
        assert!(registry.get_exact("TBranch", 13).is_some());
        assert!(registry.get_exact("TLeafI", 1).is_some());
        assert!(registry.get_exact("TLeafD", 1).is_some());
        assert!(registry.get_exact("ROOT::TIOFeatures", 7).is_some());

        remove_if_exists(&path);
    }
}
