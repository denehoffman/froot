use std::fmt;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::raw::file::FileHeader;
use crate::source::Source;
use crate::{Error, ErrorContext, FormatErrorKind, Result};

/// Opened ROOT file handle.
///
/// The initial implementation validates the file header and stores the source
/// for later key and object decoding. Higher-level directory, key, and tree
/// APIs will build on top of this type.
pub struct File {
    source: Source,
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
        self.source.path()
    }

    /// Returns the parsed ROOT file format version.
    #[must_use]
    pub fn format_version(&self) -> u32 {
        self.header.version()
    }

    fn from_source(mut source: Source) -> Result<Self> {
        let path_context = source
            .path()
            .map(|path| ErrorContext::default().with_file_path(path.to_path_buf()))
            .unwrap_or_default();

        let header = FileHeader::read_from(source.reader_mut())
            .map_err(|error| error.with_context(path_context.clone()))?;

        validate_file_length(source.reader_mut(), &header)
            .map_err(|error| error.with_context(path_context))?;

        Ok(Self { source, header })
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
