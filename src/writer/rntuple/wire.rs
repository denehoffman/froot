use super::{
    super::encode::{self, Encoder},
    RNTupleWriteField, column_count, physical_columns,
};
use crate::rntuple::{FOOTER, HEADER, PAGE_LIST, native::packed_bytes};
use std::io::{self, Seek, Write};
use xxhash_rust::xxh3::{Xxh3, xxh3_64};

const BLOB_CLASS: &[u8] = b"RBlob";
const WRITER: &[u8] = b"froot";
const ARRAY_PREFIX: &[u8] = b"std::array<";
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

fn field_size(name: &[u8], type_bytes: usize, repetitive: bool) -> usize {
    RECORD
        + 16
        + string_size(name)
        + 4
        + type_bytes
        + 2 * string_size(b"")
        + if repetitive { 8 } else { 0 }
}

const COLUMN_RECORD: usize = RECORD + 12;

pub(super) struct HeaderLayout {
    pub(super) bytes: usize,
    field_list: usize,
    fields: usize,
    columns: usize,
}

fn layer_bytes(n: usize) -> usize {
    ARRAY_PREFIX.len() + 2 + n.ilog10() as usize + 1
}

fn type_size(name: &[u8], axes: &[usize]) -> Option<usize> {
    axes.iter().try_fold(name.len(), |size, &axis| {
        size.checked_add(layer_bytes(axis))
    })
}

pub(super) fn header_layout<'t>(
    name: &[u8],
    target: impl ExactSizeIterator<Item = RNTupleWriteField<'t>> + Clone,
) -> Option<HeaderLayout> {
    let mut fields = 0usize;
    let mut field_list = LIST;
    for field in target.clone() {
        let mut type_bytes = type_size(field.type_name(), field.dimensions())?;
        for (depth, repetition) in field
            .dimensions()
            .iter()
            .copied()
            .map(Some)
            .chain(std::iter::once(None))
            .enumerate()
        {
            let name = if depth == 0 { field.name() } else { b"_0" };
            // Once an intermediate list exceeds a single blob there is no viable header.
            if type_bytes > MAX_BLOB || name.len() > MAX_BLOB || field_list > MAX_BLOB {
                return None;
            }
            fields += 1;
            field_list =
                field_list.checked_add(field_size(name, type_bytes, repetition.is_some()))?;
            if let Some(repetition) = repetition {
                type_bytes -= layer_bytes(repetition);
            }
        }
    }
    let columns = target
        .map(|field| column_count(field.shape()))
        .sum::<usize>();
    let column_bytes = columns.checked_mul(COLUMN_RECORD)?;
    let bytes =
        (ENVELOPE + 8 + string_size(name) + string_size(b"") + string_size(WRITER) + 3 * LIST)
            .checked_add(field_list)?
            .checked_add(column_bytes)?;
    (bytes <= MAX_BLOB).then_some(HeaderLayout {
        bytes,
        field_list,
        fields,
        columns,
    })
}

pub(super) fn header<'t, W: Write + Seek>(
    output: &mut Encoder<'_, W>,
    name: &[u8],
    target: impl ExactSizeIterator<Item = RNTupleWriteField<'t>> + Clone,
    layout: HeaderLayout,
) -> io::Result<(Blob, u64)> {
    let (mut w, location) = Envelope::new(output, HEADER, layout.bytes)?;
    w.u64(0)?; // Feature flags
    w.string(name)?;
    w.string(b"")?;
    w.string(WRITER)?;

    w.list(layout.field_list, layout.fields)?;
    let mut id = 0u32;
    for field in target.clone() {
        let type_name = field.type_name();
        let mut type_bytes =
            type_size(type_name, field.dimensions()).expect("validated header type length");
        for depth in 0..=field.dimensions().len() {
            let axes = &field.dimensions()[depth..];
            let name = if depth == 0 { field.name() } else { b"_0" };
            w.record(field_size(name, type_bytes, !axes.is_empty()))?;
            w.u32(0)?; // Field version
            w.u32(0)?; // Type version
            w.u32(if depth == 0 { id } else { id - 1 })?;
            w.u16(0)?; // Plain role
            w.u16(u16::from(!axes.is_empty()))?;
            w.string(name)?;
            w.type_name(type_name, axes, type_bytes)?;
            w.string(b"")?; // Type alias
            w.string(b"")?; // Description
            if let Some(&axis) = axes.first() {
                w.u64(axis as u64)?;
                type_bytes -= layer_bytes(axis);
            }
            id += 1;
        }
    }

    w.list(LIST + layout.columns * COLUMN_RECORD, layout.columns)?;
    for column in physical_columns(
        target.map(|field| (field.shape(), field.dimensions().len())),
        layout.columns,
    ) {
        w.record(COLUMN_RECORD)?;
        w.u16(column.type_code)?;
        w.u16(column.bits_on_storage)?;
        w.u32(column.field.index())?;
        w.u16(0)?; // Column flags
        w.u16(column.representation_index)?;
    }
    w.list(LIST, 0)?; // Aliases
    w.list(LIST, 0)?; // Extra type information
    Ok((location, w.finish()?))
}

const CLUSTER_SUMMARY: usize = RECORD + 16;
pub(super) const COLUMN_RANGE: usize = LIST + 12;

pub(super) const fn page_list_size(columns: usize, total_pages: usize) -> usize {
    ENVELOPE
        + 8
        + LIST
        + CLUSTER_SUMMARY
        + 2 * LIST
        + columns * COLUMN_RANGE
        + total_pages * PAGE_LOCATION_SIZE
}

pub(super) fn page_list<'a, W: Write + Seek>(
    output: &mut Encoder<'_, W>,
    header_checksum: u64,
    first: u64,
    entries: u64,
    columns: impl ExactSizeIterator<Item = (u64, u16, &'a [PageLocation])> + Clone,
) -> io::Result<Blob> {
    let column_count = columns.len();
    let (mut w, location) = Envelope::new(
        output,
        PAGE_LIST,
        page_list_size(
            column_count,
            columns.clone().map(|(_, _, pages)| pages.len()).sum(),
        ),
    )?;
    w.u64(header_checksum)?;
    w.list(LIST + CLUSTER_SUMMARY, 1)?;
    w.record(CLUSTER_SUMMARY)?;
    w.u64(first)?;
    w.u64(entries)?; // Cluster flags occupy the upper eight bits

    let column_list = LIST
        + columns
            .clone()
            .map(|(_, _, pages)| COLUMN_RANGE + pages.len() * PAGE_LOCATION_SIZE)
            .sum::<usize>();
    w.list(LIST + column_list, 1)?;
    w.list(column_list, column_count)?;
    for (first_element, bits, pages) in columns {
        let page_range = COLUMN_RANGE + pages.len() * PAGE_LOCATION_SIZE;
        w.list(page_range, pages.len())?;
        for page in pages {
            w.u32((-(page.elements as i32)) as u32)?; // The sign bit announces the checksum
            w.u32(packed_bytes(bits, u64::from(page.elements)) as u32)?;
            w.u64(page.offset)?;
        }
        w.u64(first_element)?;
        w.u32(0)?; // Raw column compression settings
    }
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

    fn type_name(&mut self, name: &[u8], axes: &[usize], bytes: usize) -> io::Result<()> {
        self.u32(bytes as u32)?;
        for _ in axes {
            self.bytes(ARRAY_PREFIX)?;
        }
        self.bytes(name)?;
        for &axis in axes.iter().rev() {
            let mut digits = [0; 20];
            let mut first = digits.len();
            let mut remaining = axis;
            while remaining > 0 {
                first -= 1;
                digits[first] = b'0' + (remaining % 10) as u8;
                remaining /= 10;
            }
            self.bytes(b",")?;
            self.bytes(&digits[first..])?;
            self.bytes(b">")?;
        }
        Ok(())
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
