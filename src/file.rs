use std::cell::RefCell;
use std::fmt;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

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
    path: Option<PathBuf>,
    source: RefCell<Source>,
    header: FileHeader,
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
        self.path.as_deref()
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
        let mut source = self.source.borrow_mut();
        let path_context = self.path_context();

        let directory = read_root_directory_header(source.reader_mut(), &self.header)
            .map_err(|error| error.with_context(path_context.clone()))?;
        let keys = read_keys_list(source.reader_mut(), &directory)
            .map_err(|error| error.with_context(path_context))?;

        Ok(keys.into_iter().map(Key::from).collect())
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
            path,
            source: RefCell::new(source),
            header,
        })
    }

    fn path_context(&self) -> ErrorContext {
        self.path
            .clone()
            .map(|path| ErrorContext::default().with_file_path(path))
            .unwrap_or_default()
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
