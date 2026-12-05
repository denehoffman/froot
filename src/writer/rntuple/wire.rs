use super::super::encode::{self, Encoder};
use crate::rntuple::{FOOTER, HEADER, INT32_COLUMN, PAGE_LIST};
use std::io::{self, Seek, Write};
use xxhash_rust::xxh3::{Xxh3, xxh3_64};

const BLOB_CLASS: &[u8] = b"RBlob";
const WRITER: &[u8] = b"froot";
const I32_NAME: &[u8] = b"std::int32_t";
const LIST: usize = 12;
const RECORD: usize = 8;
const ENVELOPE: usize = 16;
const ANCHOR_MEMBERS: usize = 64;
pub(super) const ANCHOR_SIZE: usize = 6 + ANCHOR_MEMBERS + 8;
pub(super) const MAX_BLOB: usize = 1 << 30;
pub(super) const BLOB_KEY: usize = encode::key_bytes(BLOB_CLASS, b"", b"", false);
pub(super) const PAGE_LOCATION_SIZE: usize = 16;
pub(super) const GROUP_SIZE: usize = RECORD + 40;

#[derive(Clone, Copy, Default)]
pub(super) struct Blob {
    offset: u64,
    bytes: u32,
}

#[derive(Clone, Copy, Default)]
pub(super) struct PageLocation {
    pub(super) elements: u32,
    pub(super) offset: u64,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Group {
    pub(super) first_entry: u64,
    pub(super) entries: u64,
    pub(super) page_list: Blob,
}

fn blob<W: Write + Seek>(output: &mut Encoder<'_, W>, size: usize) -> io::Result<Blob> {
    let key = output.pos;
    output.key(BLOB_CLASS, b"", b"", key, encode::BEGIN, size)?;
    Ok(Blob {
        offset: output.pos,
        bytes: size as u32,
    })
}

pub(super) fn page<W: Write + Seek>(
    output: &mut Encoder<'_, W>,
    payload: &mut [u8],
) -> io::Result<u64> {
    let (data, checksum) = payload.split_at_mut(payload.len() - 8);
    checksum.copy_from_slice(&xxh3_64(data).to_le_bytes());
    let location = blob(output, payload.len())?;
    output.bytes(payload)?;
    Ok(location.offset)
}

fn string_size(value: &[u8]) -> usize {
    4 + value.len()
}

fn field_size(field: &[u8]) -> usize {
    RECORD + 16 + string_size(field) + string_size(I32_NAME) + 2 * string_size(b"")
}

pub(super) fn header_size(name: &[u8], field: &[u8]) -> usize {
    ENVELOPE
        + 8
        + string_size(name)
        + string_size(b"")
        + string_size(WRITER)
        + 4 * LIST
        + field_size(field)
        + COLUMN_RECORD
}

const COLUMN_RECORD: usize = RECORD + 12;

pub(super) fn header<W: Write + Seek>(
    output: &mut Encoder<'_, W>,
    name: &[u8],
    field: &[u8],
) -> io::Result<(Blob, u64)> {
    let (mut w, location) = Envelope::new(output, HEADER, header_size(name, field))?;
    w.u64(0)?; // Feature flags
    w.string(name)?;
    w.string(b"")?;
    w.string(WRITER)?;

    let size = field_size(field);
    w.list(LIST + size, 1)?;
    w.record(size)?;
    w.u32(0)?; // Field version
    w.u32(0)?; // Type version
    w.u32(0)?; // Self ID denotes a top-level field
    w.u16(0)?; // Plain role
    w.u16(0)?; // Field flags
    w.string(field)?;
    w.string(I32_NAME)?;
    w.string(b"")?; // Type alias
    w.string(b"")?; // Description

    w.list(LIST + COLUMN_RECORD, 1)?;
    w.record(COLUMN_RECORD)?;
    w.u16(INT32_COLUMN)?;
    w.u16(32)?;
    w.u32(0)?; // Field ID
    w.u16(0)?; // Column flags
    w.u16(0)?; // Representation index
    w.list(LIST, 0)?; // Aliases
    w.list(LIST, 0)?; // Extra type information
    Ok((location, w.finish()?))
}

const CLUSTER_SUMMARY: usize = RECORD + 16;

pub(super) const fn page_list_size(count: usize) -> usize {
    ENVELOPE + 8 + LIST + CLUSTER_SUMMARY + 3 * LIST + count * PAGE_LOCATION_SIZE + 12
}

pub(super) fn page_list<W: Write + Seek>(
    output: &mut Encoder<'_, W>,
    header_checksum: u64,
    first: u64,
    entries: u64,
    pages: &[PageLocation],
) -> io::Result<Blob> {
    let (mut w, location) = Envelope::new(output, PAGE_LIST, page_list_size(pages.len()))?;
    w.u64(header_checksum)?;
    w.list(LIST + CLUSTER_SUMMARY, 1)?;
    w.record(CLUSTER_SUMMARY)?;
    w.u64(first)?;
    w.u64(entries)?; // Cluster flags occupy the upper eight bits

    let page_range = LIST + pages.len() * PAGE_LOCATION_SIZE + 12;
    w.list(2 * LIST + page_range, 1)?; // One cluster in the group
    w.list(LIST + page_range, 1)?; // One physical column in the cluster
    w.list(page_range, pages.len())?;
    for page in pages {
        w.u32((-(page.elements as i32)) as u32)?; // The sign bit announces the checksum
        w.u32(page.elements * 4)?; // The stored length excludes the checksum
        w.u64(page.offset)?;
    }
    w.u64(first)?; // Global scalar element index at the start of the cluster
    w.u32(0)?; // Raw column compression settings
    w.finish()?;
    Ok(location)
}

const SCHEMA_EXTENSION: usize = RECORD + 4 * LIST;
pub(super) const fn footer_size(groups: usize) -> usize {
    ENVELOPE + 16 + SCHEMA_EXTENSION + 2 * LIST + groups * GROUP_SIZE
}

pub(super) fn footer<W: Write + Seek>(
    output: &mut Encoder<'_, W>,
    header_checksum: u64,
    groups: &[Group],
) -> io::Result<Blob> {
    let (mut w, location) = Envelope::new(output, FOOTER, footer_size(groups.len()))?;
    w.u64(0)?;
    w.u64(header_checksum)?;
    w.record(SCHEMA_EXTENSION)?;
    for _ in 0..4 {
        w.list(LIST, 0)?;
    }
    w.list(LIST + groups.len() * GROUP_SIZE, groups.len())?;
    for group in groups {
        w.record(GROUP_SIZE)?;
        w.u64(group.first_entry)?;
        w.u64(group.entries)?;
        w.u32(1)?; // One cluster in the group
        w.u64(u64::from(group.page_list.bytes))?;
        w.u32(group.page_list.bytes)?;
        w.u64(group.page_list.offset)?;
    }
    w.list(LIST, 0)?; // Attribute sets
    w.finish()?;
    Ok(location)
}

pub(super) fn anchor(header: Blob, footer: Blob) -> [u8; ANCHOR_SIZE] {
    let mut bytes = [0; ANCHOR_SIZE];
    // Classic ROOT byte count excludes its own word and the trailing checksum.
    bytes[..4].copy_from_slice(&(0x4000_0000 | (ANCHOR_MEMBERS as u32 + 2)).to_be_bytes());
    let versions = [2u16, 1, 0, 2, 0]; // Anchor class, then epoch/major/minor/patch
    for (out, version) in bytes[4..14].as_chunks_mut::<2>().0.iter_mut().zip(versions) {
        *out = version.to_be_bytes();
    }
    let members = [
        header.offset,
        u64::from(header.bytes),
        u64::from(header.bytes),
        footer.offset,
        u64::from(footer.bytes),
        u64::from(footer.bytes),
        MAX_BLOB as u64,
    ];
    let checksum_start = ANCHOR_SIZE - 8;
    for (out, value) in bytes[14..checksum_start]
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(members)
    {
        *out = value.to_be_bytes();
    }
    let checksum = xxh3_64(&bytes[6..checksum_start]);
    bytes[checksum_start..].copy_from_slice(&checksum.to_be_bytes());
    bytes
}

struct Envelope<'a, 'w, W> {
    output: &'a mut Encoder<'w, W>,
    hash: Xxh3,
    checksum_offset: u64,
}

impl<'a, 'w, W: Write + Seek> Envelope<'a, 'w, W> {
    fn new(output: &'a mut Encoder<'w, W>, kind: u16, size: usize) -> io::Result<(Self, Blob)> {
        let location = blob(output, size)?;
        let mut w = Self {
            output,
            hash: Xxh3::new(),
            checksum_offset: location.offset + size as u64 - 8,
        };
        w.u64(((size as u64) << 16) | u64::from(kind))?;
        Ok((w, location))
    }

    fn bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.output.bytes(bytes)?;
        self.hash.update(bytes);
        Ok(())
    }

    fn u16(&mut self, value: u16) -> io::Result<()> {
        self.bytes(&value.to_le_bytes())
    }

    fn u32(&mut self, value: u32) -> io::Result<()> {
        self.bytes(&value.to_le_bytes())
    }

    fn u64(&mut self, value: u64) -> io::Result<()> {
        self.bytes(&value.to_le_bytes())
    }

    fn string(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.u32(bytes.len() as u32)?;
        self.bytes(bytes)
    }

    fn list(&mut self, size: usize, count: usize) -> io::Result<()> {
        self.u64((-(size as i64)) as u64)?;
        self.u32(count as u32)
    }

    fn record(&mut self, size: usize) -> io::Result<()> {
        self.u64(size as u64)
    }

    fn finish(self) -> io::Result<u64> {
        if self.output.pos != self.checksum_offset {
            return Err(io::Error::other(
                "RNTuple envelope size differs from its layout",
            ));
        }
        let digest = self.hash.digest();
        self.output.bytes(&digest.to_le_bytes())?;
        Ok(digest)
    }
}
