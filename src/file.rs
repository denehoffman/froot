use std::cell::RefCell;
use std::fmt;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::directory::Directory;
use crate::key::Key;
use crate::object::Object;
use crate::raw::file::{
    DirectoryHeader, FileHeader, read_directory_header, read_root_directory_header,
};
use crate::raw::key::read_keys_list;
use crate::source::Source;
use crate::tree::Tree;
use crate::writer::write_empty_root_file;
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
    state: Rc<FileState>,
    header: FileHeader,
    is_closed: bool,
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
    /// This initial writer constructor creates or truncates the target path,
    /// writes a finalized empty ROOT file image, and then reopens it as a
    /// normal [`File`] handle.
    ///
    /// ```no_run
    /// let file = froot::File::create("out.root")?;
    /// # let _ = file;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn create(path: impl AsRef<Path>) -> Result<Self> {
        write_empty_root_file(path.as_ref())?;
        Self::open(path)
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
        self.state.path.as_deref()
    }

    /// Returns the parsed ROOT file format version.
    #[must_use]
    pub fn format_version(&self) -> u32 {
        self.header.version()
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
        let mut source = self.state.source.borrow_mut();
        let path_context = self.state.path_context();
        let directory = read_root_directory_header(source.reader_mut(), &self.header)
            .map_err(|error| error.with_context(path_context))?;

        Ok(Directory::root(
            Rc::clone(&self.state),
            self.header.version(),
            directory,
        ))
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
        let mut source = self.state.source.borrow_mut();
        let path_context = self.state.path_context();

        let directory = read_root_directory_header(source.reader_mut(), &self.header)
            .map_err(|error| error.with_context(path_context.clone()))?;
        let keys = collect_directory_keys(
            source.reader_mut(),
            &self.state,
            &self.header,
            &directory,
            None,
        )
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

    /// Closes the file handle.
    ///
    /// The current `File::create` path writes a fully finalized empty file
    /// immediately, so `close()` does not perform additional backpatching yet.
    /// The method exists now so callers can use the same explicit-finalization
    /// shape that later writer milestones will rely on.
    ///
    /// ```no_run
    /// let file = froot::File::create("out.root")?;
    /// file.close()?;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn close(self) -> Result<()> {
        let mut this = self;
        this.finish_impl()
    }

    fn from_source(mut source: Source) -> Result<Self> {
        let path = source.path().map(Path::to_path_buf);
        let path_context = path
            .clone()
            .map(|path| ErrorContext::default().with_file_path(path))
            .unwrap_or_default();

        let header = FileHeader::read_from(source.reader_mut())
            .map_err(|error| error.with_context(path_context.clone()))?;

        validate_file_length(source.reader_mut(), &header)
            .map_err(|error| error.with_context(path_context))?;

        Ok(Self {
            state: Rc::new(FileState {
                path,
                source: RefCell::new(source),
            }),
            header,
            is_closed: false,
        })
    }

    fn lookup_context(&self, path: &str) -> ErrorContext {
        let mut context = self.state.path_context();
        context.object_path = Some(path.to_owned());
        context
    }

    fn finish_impl(&mut self) -> Result<()> {
        self.is_closed = true;
        Ok(())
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
