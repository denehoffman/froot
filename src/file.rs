use std::cell::{Cell, RefCell};
use std::fmt;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::directory::Directory;
use crate::key::Key;
use crate::object::Object;
use crate::raw::file::{
    DEFAULT_FILE_VERSION, DirectoryHeader, FileHeader, read_directory_header,
    read_root_directory_header,
};
use crate::raw::key::read_keys_list;
use crate::source::Source;
use crate::tree::Tree;
use crate::writer::{PendingWriter, TreeWriter};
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
    is_closed: Cell<bool>,
}

#[derive(Debug)]
pub(crate) struct FileState {
    pub(crate) path: Option<PathBuf>,
    pub(crate) source: RefCell<Source>,
}

impl FileState {
    pub(crate) fn path_context(&self) -> ErrorContext {
        self.path
            .clone()
            .map(|path| ErrorContext::default().with_file_path(path))
            .unwrap_or_default()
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
            pending_writer: RefCell::new(Some(PendingWriter::new(path))),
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
        let (state, header) = Self::open_reader_state(source)?;

        Ok(Self {
            path,
            state: RefCell::new(Some(state)),
            header: RefCell::new(Some(header)),
            pending_writer: RefCell::new(None),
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

    fn realize_pending_writer(&self) -> Result<()> {
        let Some(pending_writer) = self.pending_writer.borrow_mut().take() else {
            return Ok(());
        };

        pending_writer.finalize()?;
        let source = Source::open(pending_writer.path())?;
        let (state, header) = Self::open_reader_state(source)?;
        *self.state.borrow_mut() = Some(state);
        *self.header.borrow_mut() = Some(header);
        Ok(())
    }

    fn open_reader_state(mut source: Source) -> Result<(Rc<FileState>, FileHeader)> {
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
