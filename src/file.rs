use std::cell::RefCell;
use std::fmt;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::key::Key;
use crate::raw::file::{FileHeader, read_root_directory_header};
use crate::raw::key::read_keys_list;
use crate::source::Source;
use crate::{Error, ErrorContext, FormatErrorKind, Result};

/// Opened ROOT file handle.
///
/// The initial implementation validates the file header and stores the source
/// for later key and object decoding. Higher-level directory, key, and tree
/// APIs will build on top of this type.
pub struct File {
    state: Rc<FileState>,
    header: FileHeader,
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
    /// Opens a ROOT file from a local filesystem path.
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

    /// Returns metadata for the top-level keys stored in the file.
    ///
    /// The returned values are cheap metadata handles. This method does not
    /// decode object payloads.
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
        let keys = read_keys_list(source.reader_mut(), &directory)
            .map_err(|error| error.with_context(path_context))?;

        Ok(keys
            .into_iter()
            .map(|raw| Key::new(Rc::clone(&self.state), raw))
            .collect())
    }

    /// Returns metadata for a single top-level key.
    ///
    /// By default, lookup returns the newest cycle for a matching key name.
    /// An explicit cycle can be requested with `name;cycle`.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    ///
    /// let latest = file.key("Events")?;
    /// let first = file.key("Events;1")?;
    /// # let _ = (latest, first);
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn key(&self, path: &str) -> Result<Key> {
        let (name, cycle) = parse_key_path(path);
        let keys = self.keys()?;

        let key = if let Some(cycle) = cycle {
            keys.into_iter()
                .find(|key| key.name() == name && key.cycle() == cycle)
        } else {
            keys.into_iter().find(|key| key.name() == name)
        };

        key.ok_or_else(|| Error::MissingPath {
            path: path.to_owned(),
            context: Box::new(self.lookup_context(path)),
        })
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
        })
    }

    fn lookup_context(&self, path: &str) -> ErrorContext {
        let mut context = self.state.path_context();
        context.object_path = Some(path.to_owned());
        context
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

fn parse_key_path(path: &str) -> (&str, Option<u16>) {
    match path.rsplit_once(';') {
        Some((name, cycle)) if !name.is_empty() => match cycle.parse::<u16>() {
            Ok(cycle) => (name, Some(cycle)),
            Err(_) => (path, None),
        },
        _ => (path, None),
    }
}
