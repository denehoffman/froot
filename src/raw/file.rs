use std::io::{self, Read, Seek, SeekFrom, Write};

use crate::{Error, ErrorContext, FormatErrorKind, Result};

const ROOT_MAGIC: [u8; 4] = *b"root";
const LARGE_FILE_VERSION_OFFSET: u32 = 1_000_000;
const SMALL_POINTER_WIDTH: u8 = 4;
const LARGE_POINTER_WIDTH: u8 = 8;
const SMALL_HEADER_END_OFFSET: u64 = 12;
const SMALL_HEADER_SEEK_FREE_OFFSET: u64 = 16;
const SMALL_HEADER_UNITS_OFFSET: u64 = 32;
const LARGE_HEADER_END_OFFSET: u64 = 12;
const LARGE_HEADER_SEEK_FREE_OFFSET: u64 = 20;
const LARGE_HEADER_UNITS_OFFSET: u64 = 40;
pub(crate) const DEFAULT_FILE_VERSION: u32 = 63_301;
pub(crate) const DEFAULT_FILE_BEGIN: u32 = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileHeader {
    version: u32,
    begin: u32,
    end: u64,
    seek_free: u64,
    nbytes_free: u32,
    nfree: u32,
    nbytes_name: u32,
    units: u8,
    compression: u32,
    seek_info: u64,
    nbytes_info: u32,
    uuid: [u8; 18],
}

impl FileHeader {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn for_empty_file(
        end: u64,
        seek_free: u64,
        nbytes_free: u32,
        nfree: u32,
        nbytes_name: u32,
        seek_info: u64,
        nbytes_info: u32,
        uuid: [u8; 18],
    ) -> Self {
        Self {
            version: DEFAULT_FILE_VERSION,
            begin: DEFAULT_FILE_BEGIN,
            end,
            seek_free,
            nbytes_free,
            nfree,
            nbytes_name,
            units: SMALL_POINTER_WIDTH,
            compression: 101,
            seek_info,
            nbytes_info,
            uuid,
        }
    }

    pub(crate) fn read_from<R>(reader: &mut R) -> Result<Self>
    where
        R: Read + Seek + ?Sized,
    {
        reader
            .seek(SeekFrom::Start(0))
            .map_err(|source| Error::io(source, ErrorContext::default().with_offset(0)))?;

        let magic = read_array::<4, _>(reader, 0, "file header")?;
        if magic != ROOT_MAGIC {
            return Err(Error::format(
                FormatErrorKind::BadMagic,
                ErrorContext::default().with_offset(0),
            ));
        }

        let raw_version = read_u32(reader, 4, "file header")?;
        let is_large_file = raw_version >= LARGE_FILE_VERSION_OFFSET;
        let version = if is_large_file {
            raw_version - LARGE_FILE_VERSION_OFFSET
        } else {
            raw_version
        };

        let begin = read_u32(reader, 8, "file header")?;
        let end = read_pointer(
            reader,
            is_large_file,
            LARGE_HEADER_END_OFFSET,
            SMALL_HEADER_END_OFFSET,
        )?;
        let seek_free = read_pointer(
            reader,
            is_large_file,
            LARGE_HEADER_SEEK_FREE_OFFSET,
            SMALL_HEADER_SEEK_FREE_OFFSET,
        )?;
        let nbytes_free = read_u32(reader, if is_large_file { 28 } else { 20 }, "file header")?;
        let nfree = read_u32(reader, if is_large_file { 32 } else { 24 }, "file header")?;
        let nbytes_name = read_u32(reader, if is_large_file { 36 } else { 28 }, "file header")?;
        let units = read_u8(
            reader,
            if is_large_file {
                LARGE_HEADER_UNITS_OFFSET
            } else {
                SMALL_HEADER_UNITS_OFFSET
            },
            "file header",
        )?;
        let compression = read_u32(reader, if is_large_file { 41 } else { 33 }, "file header")?;
        let seek_info = read_pointer(reader, is_large_file, 45, 37)?;
        let nbytes_info = read_u32(reader, if is_large_file { 53 } else { 41 }, "file header")?;
        let uuid = read_array::<18, _>(reader, if is_large_file { 57 } else { 45 }, "file header")?;

        let header = Self {
            version,
            begin,
            end,
            seek_free,
            nbytes_free,
            nfree,
            nbytes_name,
            units,
            compression,
            seek_info,
            nbytes_info,
            uuid,
        };

        header.validate(is_large_file)?;

        reader
            .seek(SeekFrom::Start(0))
            .map_err(|source| Error::io(source, ErrorContext::default().with_offset(0)))?;

        Ok(header)
    }

    pub(crate) fn begin(&self) -> u32 {
        self.begin
    }

    pub(crate) fn end(&self) -> u64 {
        self.end
    }

    pub(crate) fn version(&self) -> u32 {
        self.version
    }

    pub(crate) fn nbytes_name(&self) -> u32 {
        self.nbytes_name
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn seek_info(&self) -> u64 {
        self.seek_info
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn nbytes_info(&self) -> u32 {
        self.nbytes_info
    }

    pub(crate) fn write_to<W>(&self, writer: &mut W) -> io::Result<()>
    where
        W: Write + ?Sized,
    {
        writer.write_all(&ROOT_MAGIC)?;
        writer.write_all(&self.version.to_be_bytes())?;
        writer.write_all(&self.begin.to_be_bytes())?;
        writer.write_all(&u32::try_from(self.end).unwrap_or(u32::MAX).to_be_bytes())?;
        writer.write_all(
            &u32::try_from(self.seek_free)
                .unwrap_or(u32::MAX)
                .to_be_bytes(),
        )?;
        writer.write_all(&self.nbytes_free.to_be_bytes())?;
        writer.write_all(&self.nfree.to_be_bytes())?;
        writer.write_all(&self.nbytes_name.to_be_bytes())?;
        writer.write_all(&[self.units])?;
        writer.write_all(&self.compression.to_be_bytes())?;
        writer.write_all(
            &u32::try_from(self.seek_info)
                .unwrap_or(u32::MAX)
                .to_be_bytes(),
        )?;
        writer.write_all(&self.nbytes_info.to_be_bytes())?;
        writer.write_all(&self.uuid)?;
        Ok(())
    }

    fn validate(&self, is_large_file: bool) -> Result<()> {
        if self.begin == 0 {
            return Err(Error::format(
                FormatErrorKind::InvalidOffset {
                    field: "fBEGIN",
                    value: 0,
                },
                ErrorContext::default().with_offset(8),
            ));
        }

        if self.end < u64::from(self.begin) {
            return Err(Error::format(
                FormatErrorKind::ImpossibleRange {
                    what: "fEND before fBEGIN",
                },
                ErrorContext::default().with_offset(if is_large_file {
                    LARGE_HEADER_END_OFFSET
                } else {
                    SMALL_HEADER_END_OFFSET
                }),
            ));
        }

        let expected_units = if is_large_file {
            LARGE_POINTER_WIDTH
        } else {
            SMALL_POINTER_WIDTH
        };

        if self.units != expected_units {
            return Err(Error::format(
                FormatErrorKind::InvalidLength {
                    field: "fUnits",
                    value: i64::from(self.units),
                },
                ErrorContext::default().with_offset(if is_large_file {
                    LARGE_HEADER_UNITS_OFFSET
                } else {
                    SMALL_HEADER_UNITS_OFFSET
                }),
            ));
        }

        if self.nbytes_name == 0 {
            return Err(Error::format(
                FormatErrorKind::InvalidLength {
                    field: "fNbytesName",
                    value: 0,
                },
                ErrorContext::default().with_offset(if is_large_file { 36 } else { 28 }),
            ));
        }

        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DirectoryHeader {
    nbytes_keys: u32,
    seek_dir: u64,
    seek_parent: u64,
    seek_keys: u64,
}

impl DirectoryHeader {
    pub(crate) fn nbytes_keys(&self) -> u32 {
        self.nbytes_keys
    }

    pub(crate) fn seek_keys(&self) -> u64 {
        self.seek_keys
    }
}

pub(crate) fn read_root_directory_header<R>(
    reader: &mut R,
    file_header: &FileHeader,
) -> Result<DirectoryHeader>
where
    R: Read + Seek + ?Sized,
{
    read_directory_header(
        reader,
        u64::from(file_header.begin()),
        file_header.nbytes_name(),
        file_header.version(),
        "root directory record",
    )
}

pub(crate) fn read_directory_header<R>(
    reader: &mut R,
    start: u64,
    nbytes_name: u32,
    file_version: u32,
    section: &'static str,
) -> Result<DirectoryHeader>
where
    R: Read + Seek + ?Sized,
{
    let nbytes_name = usize::try_from(nbytes_name).map_err(|_| {
        Error::format(
            FormatErrorKind::InvalidLength {
                field: "fNbytesName",
                value: i64::MAX,
            },
            ErrorContext::default().with_offset(start),
        )
    })?;

    if !(10..=10_000).contains(&nbytes_name) {
        return Err(Error::format(
            FormatErrorKind::InvalidLength {
                field: "fNbytesName",
                value: i64::try_from(nbytes_name).unwrap_or(i64::MAX),
            },
            ErrorContext::default().with_offset(start),
        ));
    }

    let directory_size = directory_header_size(file_version);
    let record_size = nbytes_name.checked_add(directory_size).ok_or_else(|| {
        Error::format(
            FormatErrorKind::InvalidLength {
                field: "directory record size",
                value: i64::try_from(nbytes_name).unwrap_or(i64::MAX),
            },
            ErrorContext::default().with_offset(start),
        )
    })?;
    let mut buffer = vec![0_u8; record_size];

    reader
        .seek(SeekFrom::Start(start))
        .map_err(|source| Error::io(source, ErrorContext::default().with_offset(start)))?;
    read_exact(reader, &mut buffer, start, section)?;

    let mut cursor = BufferCursor::new(
        &buffer[nbytes_name..],
        start + u64::try_from(nbytes_name).unwrap_or(u64::MAX),
    );
    let version = cursor.read_u16(section)?;
    let has_large_pointers = version > 1000;
    let version_dir = version % 1000;

    cursor.skip(4, section)?;
    cursor.skip(4, section)?;

    let nbytes_keys = cursor.read_u32(section)?;
    cursor.skip(4, section)?;
    let seek_dir = cursor.read_pointer(has_large_pointers, section)?;
    let seek_parent = cursor.read_pointer(has_large_pointers, section)?;
    let seek_keys = cursor.read_pointer(has_large_pointers, section)?;

    if version_dir > 2 {
        cursor.skip(18, section)?;
    }

    if seek_dir != start {
        return Err(Error::format(
            FormatErrorKind::InvalidOffset {
                field: "fSeekDir",
                value: seek_dir,
            },
            ErrorContext::default().with_offset(start),
        ));
    }

    if nbytes_keys > 0 && seek_keys == 0 {
        return Err(Error::format(
            FormatErrorKind::InvalidOffset {
                field: "fSeekKeys",
                value: seek_keys,
            },
            ErrorContext::default().with_offset(start),
        ));
    }

    Ok(DirectoryHeader {
        nbytes_keys,
        seek_dir,
        seek_parent,
        seek_keys,
    })
}

pub(crate) fn directory_header_size(file_version: u32) -> usize {
    let mut size = 22 + 4 + 4 + 18;
    if file_version >= 40_000 {
        size += 12;
    }
    size
}

fn read_pointer<R>(
    reader: &mut R,
    is_large_file: bool,
    large_offset: u64,
    small_offset: u64,
) -> Result<u64>
where
    R: Read + ?Sized,
{
    if is_large_file {
        read_u64(reader, large_offset, "file header")
    } else {
        read_u32(reader, small_offset, "file header").map(u64::from)
    }
}

fn read_u8<R>(reader: &mut R, offset: u64, section: &'static str) -> Result<u8>
where
    R: Read + ?Sized,
{
    let mut bytes = [0_u8; 1];
    read_exact(reader, &mut bytes, offset, section)?;
    Ok(bytes[0])
}

fn read_u32<R>(reader: &mut R, offset: u64, section: &'static str) -> Result<u32>
where
    R: Read + ?Sized,
{
    let bytes = read_array::<4, _>(reader, offset, section)?;
    Ok(u32::from_be_bytes(bytes))
}

fn read_u64<R>(reader: &mut R, offset: u64, section: &'static str) -> Result<u64>
where
    R: Read + ?Sized,
{
    let bytes = read_array::<8, _>(reader, offset, section)?;
    Ok(u64::from_be_bytes(bytes))
}

fn read_array<const N: usize, R>(
    reader: &mut R,
    offset: u64,
    section: &'static str,
) -> Result<[u8; N]>
where
    R: Read + ?Sized,
{
    let mut bytes = [0_u8; N];
    read_exact(reader, &mut bytes, offset, section)?;
    Ok(bytes)
}

fn read_exact<R>(
    reader: &mut R,
    buffer: &mut [u8],
    offset: u64,
    section: &'static str,
) -> Result<()>
where
    R: Read + ?Sized,
{
    match reader.read_exact(buffer) {
        Ok(()) => Ok(()),
        Err(source) if source.kind() == io::ErrorKind::UnexpectedEof => Err(Error::format(
            FormatErrorKind::Truncated { section },
            ErrorContext::default().with_offset(offset),
        )),
        Err(source) => Err(Error::io(
            source,
            ErrorContext::default().with_offset(offset),
        )),
    }
}

struct BufferCursor<'a> {
    bytes: &'a [u8],
    position: usize,
    base_offset: u64,
}

impl<'a> BufferCursor<'a> {
    fn new(bytes: &'a [u8], base_offset: u64) -> Self {
        Self {
            bytes,
            position: 0,
            base_offset,
        }
    }

    fn read_u16(&mut self, section: &'static str) -> Result<u16> {
        let bytes = self.read_array::<2>(section)?;
        Ok(u16::from_be_bytes(bytes))
    }

    fn read_u32(&mut self, section: &'static str) -> Result<u32> {
        let bytes = self.read_array::<4>(section)?;
        Ok(u32::from_be_bytes(bytes))
    }

    fn read_u64(&mut self, section: &'static str) -> Result<u64> {
        let bytes = self.read_array::<8>(section)?;
        Ok(u64::from_be_bytes(bytes))
    }

    fn read_pointer(&mut self, is_large: bool, section: &'static str) -> Result<u64> {
        if is_large {
            self.read_u64(section)
        } else {
            self.read_u32(section).map(u64::from)
        }
    }

    fn skip(&mut self, len: usize, section: &'static str) -> Result<()> {
        let end = self.position.checked_add(len).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "buffer cursor position",
                    value: i64::MAX,
                },
                ErrorContext::default().with_offset(self.offset()),
            )
        })?;

        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                ErrorContext::default().with_offset(self.offset()),
            ));
        }

        self.position = end;
        Ok(())
    }

    fn read_array<const N: usize>(&mut self, section: &'static str) -> Result<[u8; N]> {
        let end = self.position.checked_add(N).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "buffer cursor position",
                    value: i64::MAX,
                },
                ErrorContext::default().with_offset(self.offset()),
            )
        })?;

        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                ErrorContext::default().with_offset(self.offset()),
            ));
        }

        let mut bytes = [0_u8; N];
        bytes.copy_from_slice(&self.bytes[self.position..end]);
        self.position = end;
        Ok(bytes)
    }

    fn offset(&self) -> u64 {
        self.base_offset + u64::try_from(self.position).unwrap_or(u64::MAX)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::FileHeader;

    #[test]
    fn parses_small_file_header() {
        let bytes = [
            b'r', b'o', b'o', b't', 0x00, 0x00, 0xf7, 0x45, 0x00, 0x00, 0x00, 0x64, 0x00, 0x00,
            0x01, 0xe3, 0x00, 0x00, 0x01, 0x99, 0x00, 0x00, 0x00, 0x4a, 0x00, 0x00, 0x00, 0x01,
            0x00, 0x00, 0x00, 0x60, 0x04, 0x00, 0x00, 0x00, 0x65, 0x00, 0x00, 0x01, 0x44, 0x00,
            0x00, 0x00, 0x55, 0x00, 0x01, 0x21, 0x47, 0xd3, 0x22, 0x1d, 0x82, 0x31, 0xf1, 0x8a,
            0x29, 0xc3, 0x3d, 0x57, 0xb5, 0x34, 0x63,
        ];

        let header = FileHeader::read_from(&mut Cursor::new(bytes)).unwrap();

        assert_eq!(header.version(), 63301);
        assert_eq!(header.begin(), 100);
        assert_eq!(header.end(), 483);
    }
}
