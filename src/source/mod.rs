use std::fmt;
use std::fs::File as FsFile;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use crate::{Error, ErrorContext, Result};

pub(crate) trait ReadSeek: Read + Seek {}

impl<T> ReadSeek for T where T: Read + Seek {}

pub(crate) enum Source {
    Fs { path: PathBuf, file: FsFile },
    Reader(Box<dyn ReadSeek>),
}

impl Source {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let file = FsFile::open(path).map_err(|source| {
            Error::io(
                source,
                ErrorContext::default().with_file_path(path.to_path_buf()),
            )
        })?;

        Ok(Self::Fs {
            path: path.to_path_buf(),
            file,
        })
    }

    pub(crate) fn from_reader<R>(reader: R) -> Self
    where
        R: Read + Seek + 'static,
    {
        Self::Reader(Box::new(reader))
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        match self {
            Self::Fs { path, .. } => Some(path.as_path()),
            Self::Reader(_) => None,
        }
    }

    pub(crate) fn reader_mut(&mut self) -> &mut dyn ReadSeek {
        match self {
            Self::Fs { file, .. } => file,
            Self::Reader(reader) => reader.as_mut(),
        }
    }
}

impl fmt::Debug for Source {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fs { path, .. } => formatter
                .debug_struct("Source::Fs")
                .field("path", path)
                .finish_non_exhaustive(),
            Self::Reader(_) => formatter.write_str("Source::Reader(..)"),
        }
    }
}
