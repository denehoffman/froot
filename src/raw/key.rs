use std::io::{Read, Seek, SeekFrom};

use crate::raw::compression::decompress_root_payload;
use crate::raw::file::DirectoryHeader;
use crate::{Error, ErrorContext, FormatErrorKind, Result, UnsupportedKind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RawKey {
    nbytes: u32,
    version: u16,
    objlen: u32,
    datime: u32,
    key_len: u16,
    cycle: u16,
    seek_key: u64,
    seek_pdir: u64,
    class_name: String,
    name: String,
    title: String,
}

impl RawKey {
    pub(crate) fn nbytes(&self) -> u32 {
        self.nbytes
    }

    pub(crate) fn objlen(&self) -> u32 {
        self.objlen
    }

    pub(crate) fn key_len(&self) -> u16 {
        self.key_len
    }

    pub(crate) fn cycle(&self) -> u16 {
        self.cycle
    }

    pub(crate) fn seek_key(&self) -> u64 {
        self.seek_key
    }

    pub(crate) fn class_name(&self) -> &str {
        &self.class_name
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn title(&self) -> &str {
        &self.title
    }

    pub(crate) fn payload_offset(&self) -> u64 {
        self.seek_key + u64::from(self.key_len)
    }

    pub(crate) fn is_payload_compressed(&self) -> bool {
        self.objlen > self.nbytes - u32::from(self.key_len)
    }

    fn read_from(cursor: &mut BufferCursor<'_>) -> Result<Self> {
        let nbytes = cursor.read_u32("key record")?;
        let version = cursor.read_u16("key record")?;
        let objlen = cursor.read_u32("key record")?;
        let datime = cursor.read_u32("key record")?;
        let key_len = cursor.read_u16("key record")?;
        let cycle = cursor.read_u16("key record")?;
        let has_large_pointers = version > 1000;
        let seek_key = cursor.read_pointer(has_large_pointers, "key record")?;
        let seek_pdir = cursor.read_pointer(has_large_pointers, "key record")?;
        let class_name = normalize_class_name(cursor.read_tstring("key record")?);
        let name = cursor.read_tstring("key record")?;
        let title = cursor.read_tstring("key record")?;

        if nbytes < u32::from(key_len) {
            return Err(Error::format(
                FormatErrorKind::InvalidLength {
                    field: "TKey::fNbytes",
                    value: i64::from(nbytes),
                },
                ErrorContext::default().with_offset(seek_key),
            ));
        }

        Ok(Self {
            nbytes,
            version,
            objlen,
            datime,
            key_len,
            cycle,
            seek_key,
            seek_pdir,
            class_name,
            name,
            title,
        })
    }
}

pub(crate) fn read_keys_list<R>(reader: &mut R, directory: &DirectoryHeader) -> Result<Vec<RawKey>>
where
    R: Read + Seek + ?Sized,
{
    if directory.seek_keys() == 0 || directory.nbytes_keys() == 0 {
        return Ok(Vec::new());
    }

    let size = usize::try_from(directory.nbytes_keys()).map_err(|_| {
        Error::format(
            FormatErrorKind::InvalidLength {
                field: "fNbytesKeys",
                value: i64::from(directory.nbytes_keys()),
            },
            ErrorContext::default().with_offset(directory.seek_keys()),
        )
    })?;
    let mut buffer = vec![0_u8; size];

    reader
        .seek(SeekFrom::Start(directory.seek_keys()))
        .map_err(|source| {
            Error::io(
                source,
                ErrorContext::default().with_offset(directory.seek_keys()),
            )
        })?;
    read_exact(
        reader,
        &mut buffer,
        directory.seek_keys(),
        "keys list record",
    )?;

    let mut cursor = BufferCursor::new(&buffer, directory.seek_keys());
    let header_key = RawKey::read_from(&mut cursor)?;
    if header_key.is_payload_compressed() {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "compressed keys list",
            },
            context: Box::new(ErrorContext::default().with_offset(header_key.seek_key())),
        });
    }

    let nkeys = cursor.read_u32("keys list payload")?;
    let mut keys = Vec::with_capacity(usize::try_from(nkeys).unwrap_or(0));
    for _ in 0..nkeys {
        keys.push(RawKey::read_from(&mut cursor)?);
    }

    Ok(keys)
}

pub(crate) fn read_object_payload<R>(reader: &mut R, key: &RawKey) -> Result<Vec<u8>>
where
    R: Read + Seek + ?Sized,
{
    let size = usize::try_from(key.objlen()).map_err(|_| {
        Error::format(
            FormatErrorKind::InvalidLength {
                field: "TKey::fObjlen",
                value: i64::from(key.objlen()),
            },
            ErrorContext::default().with_offset(key.payload_offset()),
        )
    })?;
    let compressed_size = if key.is_payload_compressed() {
        usize::try_from(key.nbytes() - u32::from(key.key_len())).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "compressed TKey payload size",
                    value: i64::MAX,
                },
                ErrorContext::default().with_offset(key.payload_offset()),
            )
        })?
    } else {
        size
    };
    let mut payload = vec![0_u8; compressed_size];

    reader
        .seek(SeekFrom::Start(key.payload_offset()))
        .map_err(|source| {
            Error::io(
                source,
                ErrorContext::default().with_offset(key.payload_offset()),
            )
        })?;
    read_exact(reader, &mut payload, key.payload_offset(), "object payload")?;

    if key.is_payload_compressed() {
        return decompress_root_payload(&payload, size, key.payload_offset());
    }

    Ok(payload)
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn read_key_record<R>(reader: &mut R, offset: u64, nbytes: u32) -> Result<RawKey>
where
    R: Read + Seek + ?Sized,
{
    let size = usize::try_from(nbytes).map_err(|_| {
        Error::format(
            FormatErrorKind::InvalidLength {
                field: "record size",
                value: i64::from(nbytes),
            },
            ErrorContext::default().with_offset(offset),
        )
    })?;
    let mut buffer = vec![0_u8; size];

    reader
        .seek(SeekFrom::Start(offset))
        .map_err(|source| Error::io(source, ErrorContext::default().with_offset(offset)))?;
    read_exact(reader, &mut buffer, offset, "key record")?;

    let mut cursor = BufferCursor::new(&buffer, offset);
    let key = RawKey::read_from(&mut cursor)?;
    if key.nbytes() != nbytes {
        return Err(Error::format(
            FormatErrorKind::InvalidLength {
                field: "TKey::fNbytes",
                value: i64::from(key.nbytes()),
            },
            ErrorContext::default().with_offset(offset),
        ));
    }

    Ok(key)
}

#[derive(Debug)]
pub(crate) struct BasketRecord {
    key_len: u16,
    nev_buf: u32,
    last: u32,
    payload: Vec<u8>,
}

impl BasketRecord {
    pub(crate) fn key_len(&self) -> u16 {
        self.key_len
    }

    pub(crate) fn nev_buf(&self) -> u32 {
        self.nev_buf
    }

    pub(crate) fn last(&self) -> u32 {
        self.last
    }

    pub(crate) fn payload(&self) -> &[u8] {
        &self.payload
    }
}

pub(crate) fn read_basket_record<R>(
    reader: &mut R,
    offset: u64,
    nbytes: u32,
) -> Result<BasketRecord>
where
    R: Read + Seek + ?Sized,
{
    let size = usize::try_from(nbytes).map_err(|_| {
        Error::format(
            FormatErrorKind::InvalidLength {
                field: "record size",
                value: i64::from(nbytes),
            },
            ErrorContext::default().with_offset(offset),
        )
    })?;
    let mut buffer = vec![0_u8; size];

    reader
        .seek(SeekFrom::Start(offset))
        .map_err(|source| Error::io(source, ErrorContext::default().with_offset(offset)))?;
    read_exact(reader, &mut buffer, offset, "object record")?;

    let mut cursor = BufferCursor::new(&buffer, offset);
    let key = RawKey::read_from(&mut cursor)?;
    if key.nbytes() != nbytes || key.class_name() != "TBasket" {
        return Err(Error::format(
            FormatErrorKind::InvalidBasketLayout,
            ErrorContext::default().with_offset(offset),
        ));
    }

    let _version = cursor.read_u16("TBasket header")?;
    let _buffer_size = cursor.read_u32("TBasket header")?;
    let _nev_buf_size = cursor.read_u32("TBasket header")?;
    let nev_buf = cursor.read_u32("TBasket header")?;
    let last = cursor.read_u32("TBasket header")?;
    let _header_only = cursor.read_u8("TBasket header")?;

    if cursor.position != usize::from(key.key_len()) {
        return Err(Error::format(
            FormatErrorKind::InvalidBasketLayout,
            ErrorContext::default().with_offset(offset),
        ));
    }

    let payload = &buffer[usize::from(key.key_len())..];
    let payload = if key.is_payload_compressed() {
        let size = usize::try_from(key.objlen()).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "TKey::fObjlen",
                    value: i64::from(key.objlen()),
                },
                ErrorContext::default().with_offset(key.payload_offset()),
            )
        })?;
        decompress_root_payload(payload, size, key.payload_offset())?
    } else {
        payload.to_vec()
    };

    Ok(BasketRecord {
        key_len: key.key_len(),
        nev_buf,
        last,
        payload,
    })
}

fn normalize_class_name(class_name: String) -> String {
    if class_name == "TDirectory" {
        "TDirectoryFile".to_owned()
    } else {
        class_name
    }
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
    reader
        .read_exact(buffer)
        .map_err(|source| match source.kind() {
            std::io::ErrorKind::UnexpectedEof => Error::format(
                FormatErrorKind::Truncated { section },
                ErrorContext::default().with_offset(offset),
            ),
            _ => Error::io(source, ErrorContext::default().with_offset(offset)),
        })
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

    fn read_u8(&mut self, section: &'static str) -> Result<u8> {
        let bytes = self.read_array::<1>(section)?;
        Ok(bytes[0])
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

    fn read_tstring(&mut self, section: &'static str) -> Result<String> {
        let len = self.read_u8(section)?;
        let len = if len == u8::MAX {
            usize::try_from(self.read_u32(section)?).map_err(|_| {
                Error::format(
                    FormatErrorKind::InvalidLength {
                        field: "TString length",
                        value: i64::MAX,
                    },
                    ErrorContext::default().with_offset(self.offset()),
                )
            })?
        } else {
            usize::from(len)
        };

        if len == 0 {
            return Ok(String::new());
        }

        let bytes = self.read_bytes(len, section)?;
        let end = bytes
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(bytes.len());
        std::str::from_utf8(&bytes[..end])
            .map(str::to_owned)
            .map_err(|_| {
                Error::format(
                    FormatErrorKind::InvalidUtf8,
                    ErrorContext::default().with_offset(self.offset()),
                )
            })
    }

    fn read_bytes(&mut self, len: usize, section: &'static str) -> Result<&'a [u8]> {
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

        let bytes = &self.bytes[self.position..end];
        self.position = end;
        Ok(bytes)
    }

    fn read_array<const N: usize>(&mut self, section: &'static str) -> Result<[u8; N]> {
        let bytes = self.read_bytes(N, section)?;
        let mut array = [0_u8; N];
        array.copy_from_slice(bytes);
        Ok(array)
    }

    fn offset(&self) -> u64 {
        self.base_offset + u64::try_from(self.position).unwrap_or(u64::MAX)
    }
}
