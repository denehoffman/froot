//! Stable, known-length storage. Source allocations belong to the caller and
//! are excluded from a file owner's framework-storage budget.
use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// A synchronous, stable byte source with exact positional reads.
///
/// Implementations must capture their length at construction, check ranges,
/// retry `Interrupted` reads, and handle short reads internally. Success means
/// every byte was filled. On error, destination contents are unspecified.
/// Empty ranges through EOF succeed without I/O. Contents must remain stable
/// for the reader's lifetime. Sequential sources need not be `Send` or `Sync`.
pub trait ByteSource {
    fn len(&self) -> u64;
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()>;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<T: ByteSource + ?Sized> ByteSource for &T {
    fn len(&self) -> u64 {
        (**self).len()
    }
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
        (**self).read_exact_at(offset, dst)
    }
}

impl<T: ByteSource + ?Sized> ByteSource for Box<T> {
    fn len(&self) -> u64 {
        (**self).len()
    }
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
        (**self).read_exact_at(offset, dst)
    }
}

pub(crate) fn check_range(len: u64, offset: u64, size: usize) -> io::Result<()> {
    let size = u64::try_from(size)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "range length exceeds u64"))?;
    match offset.checked_add(size) {
        Some(end) if end <= len => Ok(()),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "range exceeds source length or overflows",
        )),
    }
}

/// Borrowed or caller-owned memory, without a framework copy.
#[derive(Debug)]
pub struct MemorySource<T> {
    bytes: T,
    len: u64,
}

impl<T: AsRef<[u8]>> MemorySource<T> {
    pub fn new(bytes: T) -> Self {
        let len = bytes.as_ref().len() as u64;
        Self { bytes, len }
    }
}

impl<T: AsRef<[u8]>> ByteSource for MemorySource<T> {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
        check_range(self.len(), offset, dst.len())?;
        if dst.is_empty() {
            return Ok(());
        }
        let bytes = self.bytes.as_ref();
        let start = usize::try_from(offset)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "offset exceeds usize"))?;
        let range = bytes.get(start..start + dst.len()).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "memory source shortened after construction",
            )
        })?;
        dst.copy_from_slice(range);
        Ok(())
    }
}

/// A regular local file with captured length. External modification is outside
/// the stable-input contract; detectable truncation returns `UnexpectedEof`.
#[derive(Debug)]
pub struct FileSource {
    #[cfg(unix)]
    file: File,
    #[cfg(not(unix))]
    file: Mutex<File>,
    len: u64,
}

impl FileSource {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::new(File::open(path)?)
    }

    pub fn new(file: File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "source must be a regular file",
            ));
        }
        Ok(Self {
            #[cfg(unix)]
            file,
            #[cfg(not(unix))]
            file: Mutex::new(file),
            len: metadata.len(),
        })
    }
}

impl ByteSource for FileSource {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt;
            check_range(self.len, offset, dst.len())?;
            fill_exact(offset, dst, |at, out| self.file.read_at(out, at))
        }
        #[cfg(not(unix))]
        read_cursor_exact_at(&self.file, self.len, offset, dst)
    }
}

fn fill_exact(
    mut offset: u64,
    mut dst: &mut [u8],
    mut read: impl FnMut(u64, &mut [u8]) -> io::Result<usize>,
) -> io::Result<()> {
    while !dst.is_empty() {
        match read(offset, dst) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "incomplete positional read",
                ));
            }
            Ok(n) if n <= dst.len() => {
                offset = offset.checked_add(n as u64).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "read offset overflows")
                })?;
                dst = &mut dst[n..];
            }
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "source returned an invalid read count",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// A known-length source backed by one `Read + Seek` cursor.
///
/// Each clone shares the captured length, reader and lock. The lock covers
/// seeking and filling the entire destination, including retries and short
/// reads. Route all concurrent access to that cursor through clones of this
/// adapter. The adapter can be shared across threads when `R` implements `Send`.
/// The underlying bytes must stay stable for the reader's lifetime. A short
/// read caused by detectable truncation returns `UnexpectedEof` if the range
/// cannot be filled.
#[derive(Debug)]
pub struct CursorSource<R> {
    reader: Arc<Mutex<R>>,
    len: u64,
}

impl<R> Clone for CursorSource<R> {
    fn clone(&self) -> Self {
        Self {
            reader: Arc::clone(&self.reader),
            len: self.len,
        }
    }
}

impl<R: io::Read + io::Seek> CursorSource<R> {
    /// Take ownership of a reader and capture its length by seeking to EOF.
    pub fn new(mut reader: R) -> io::Result<Self> {
        let len = seek_retry(&mut reader, io::SeekFrom::End(0))?;
        Ok(Self {
            reader: Arc::new(Mutex::new(reader)),
            len,
        })
    }
}

fn seek_retry(reader: &mut impl io::Seek, position: io::SeekFrom) -> io::Result<u64> {
    loop {
        match reader.seek(position) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => return result,
        }
    }
}

impl<R: io::Read + io::Seek> ByteSource for CursorSource<R> {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
        read_cursor_exact_at(&self.reader, self.len, offset, dst)
    }
}

fn read_cursor_exact_at(
    reader: &Mutex<impl io::Read + io::Seek>,
    len: u64,
    offset: u64,
    dst: &mut [u8],
) -> io::Result<()> {
    check_range(len, offset, dst.len())?;
    if dst.is_empty() {
        return Ok(());
    }
    let mut reader = reader
        .lock()
        .map_err(|_| io::Error::other("source cursor lock poisoned"))?;
    if seek_retry(&mut *reader, io::SeekFrom::Start(offset))? != offset {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "source sought to an incorrect offset",
        ));
    }
    fill_exact(offset, dst, |_, out| reader.read(out))
}
