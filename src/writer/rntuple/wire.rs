use super::{
    super::encode::{self, Encoder, PayloadSize},
    RNTupleWriteField,
    composites::{Target, visit_targets},
    physical_column,
    streamed::StreamedOutput,
};
use crate::rntuple::{FOOTER, HEADER, PAGE_LIST};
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
// Reserve the wide key size because another dataset can advance the shared sink.
pub(super) const BLOB_KEY: usize = encode::key_bytes(BLOB_CLASS, b"", b"", true);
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
    /// Stored page payload excluding its trailing checksum.
    pub(super) stored_bytes: u32,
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
    payload: &[u8],
    packed_bytes: usize,
) -> io::Result<u64> {
    let checksum = xxh3_64(payload).to_le_bytes();
    let stored = payload.len() + checksum.len();
    let size = if payload.len() == packed_bytes {
        PayloadSize::raw(stored)
    } else {
        PayloadSize {
            decoded: packed_bytes,
            stored,
        }
    };
    output.key_profile(BLOB_CLASS, b"", b"", output.pos, encode::BEGIN, size)?;
    let offset = output.pos;
    output.bytes(payload)?;
    output.bytes(&checksum)?;
    Ok(offset)
}

fn string_size(value: &[u8]) -> usize {
    4 + value.len()
}

fn field_size(name: &[u8], type_bytes: usize, repetitive: bool, checksum: bool) -> usize {
    RECORD
        + 16
        + string_size(name)
        + 4
        + type_bytes
        + 2 * string_size(b"")
        + if repetitive { 8 } else { 0 }
        + if checksum { 4 } else { 0 }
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

fn type_size(target: Target<'_>) -> Option<usize> {
    let base = match target.field {
        RNTupleWriteField::Sequence { element, .. } => {
            13usize.checked_add(type_size(Target::root(*element))?)?
        }
        RNTupleWriteField::Optional { value, .. } => {
            15usize.checked_add(type_size(Target::root(*value))?)?
        }
        RNTupleWriteField::Variant { alternatives, .. } => alternatives.iter().try_fold(
            14usize + alternatives.len().saturating_sub(1),
            |len, &field| len.checked_add(type_size(Target::root(field))?),
        )?,
        RNTupleWriteField::Pair { first, second, .. } => 12usize
            .checked_add(type_size(Target::root(*first))?)?
            .checked_add(type_size(Target::root(*second))?)?,
        _ => target.field.type_name().len(),
    };
    target
        .axes
        .iter()
        .try_fold(base, |size, &axis| size.checked_add(layer_bytes(axis)))
}

pub(super) fn header_layout<'t>(
    name: &[u8],
    target: impl ExactSizeIterator<Item = RNTupleWriteField<'t>> + Clone,
) -> Option<HeaderLayout> {
    let mut fields = 0usize;
    let mut field_list = LIST;
    let mut columns = 0usize;
    visit_targets(target, |field| {
        let type_bytes = type_size(field).ok_or(())?;
        if type_bytes > MAX_BLOB || field.name.len() > MAX_BLOB || field_list > MAX_BLOB {
            return Err(());
        }
        fields += 1;
        field_list = field_list
            .checked_add(field_size(
                field.name,
                type_bytes,
                !field.axes.is_empty(),
                field.field.streamed_target().is_some(),
            ))
            .ok_or(())?;
        columns += field.encodings().into_iter().flatten().count();
        Ok(())
    })
    .ok()?;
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
    streamed: Option<&StreamedOutput>,
) -> io::Result<(Blob, u64)> {
    let (mut w, location) = Envelope::new(output, HEADER, layout.bytes)?;
    w.u64(0)?; // Feature flags
    w.string(name)?;
    w.string(b"")?;
    w.string(WRITER)?;

    w.list(layout.field_list, layout.fields)?;
    visit_targets(target.clone(), |field| {
        let type_bytes = type_size(field).expect("validated header type length");
        w.record(field_size(
            field.name,
            type_bytes,
            !field.axes.is_empty(),
            field.field.streamed_target().is_some(),
        ))?;
        let streamed = field.field.streamed_target().map(|target| {
            streamed
                .expect("prepared streamed fields")
                .target_for(target)
        });
        w.u32(0)?;
        w.u32(streamed.map_or(0, |class| u32::from(class.version())))?;
        w.u32(field.parent)?;
        w.u16(field.role())?;
        w.u16(u16::from(!field.axes.is_empty()) | (u16::from(streamed.is_some()) << 2))?;
        w.string(field.name)?;
        w.u32(type_bytes as u32)?;
        write_type(&mut w, field)?;
        w.string(b"")?;
        w.string(b"")?;
        if let Some(&axis) = field.axes.first() {
            w.u64(axis as u64)?;
        }
        if let Some(class) = streamed {
            w.u32(class.checksum())?;
        }
        Ok::<_, io::Error>(())
    })?;

    w.list(LIST + layout.columns * COLUMN_RECORD, layout.columns)?;
    let mut id = 0;
    visit_targets(target, |field| {
        for encoding in field.encodings().into_iter().flatten() {
            let column = physical_column(id, field.id, encoding);
            w.record(COLUMN_RECORD)?;
            w.u16(column.type_code)?;
            w.u16(column.bits_on_storage)?;
            w.u32(column.field.index())?;
            w.u16(0)?;
            w.u16(column.representation_index)?;
            id += 1;
        }
        Ok::<_, io::Error>(())
    })?;
    w.list(LIST, 0)?; // Aliases
    w.list(LIST, 0)?; // Extra type information
    Ok((location, w.finish()?))
}

fn write_type<W: Write + Seek>(w: &mut Envelope<'_, '_, W>, target: Target<'_>) -> io::Result<()> {
    for _ in target.axes {
        w.bytes(ARRAY_PREFIX)?;
    }
    match target.field {
        RNTupleWriteField::Sequence { element, .. } => {
            w.bytes(b"std::vector<")?;
            write_type(w, Target::root(*element))?;
            w.bytes(b">")?;
        }
        RNTupleWriteField::Optional { value, .. } => {
            w.bytes(b"std::optional<")?;
            write_type(w, Target::root(*value))?;
            w.bytes(b">")?;
        }
        RNTupleWriteField::Variant { alternatives, .. } => {
            w.bytes(b"std::variant<")?;
            for (index, &field) in alternatives.iter().enumerate() {
                if index > 0 {
                    w.bytes(b",")?;
                }
                write_type(w, Target::root(field))?;
            }
            w.bytes(b">")?;
        }
        RNTupleWriteField::Pair { first, second, .. } => {
            w.bytes(b"std::pair<")?;
            write_type(w, Target::root(*first))?;
            w.bytes(b",")?;
            write_type(w, Target::root(*second))?;
            w.bytes(b">")?;
        }
        field => w.bytes(field.type_name())?,
    }
    for &axis in target.axes.iter().rev() {
        w.bytes(b",")?;
        w.decimal(axis)?;
        w.bytes(b">")?;
    }
    Ok(())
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
    compression_settings: u32,
    columns: impl ExactSizeIterator<Item = (u64, &'a [PageLocation])> + Clone,
) -> io::Result<Blob> {
    let column_count = columns.len();
    let (mut w, location) = Envelope::new(
        output,
        PAGE_LIST,
        page_list_size(
            column_count,
            columns.clone().map(|(_, pages)| pages.len()).sum(),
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
            .map(|(_, pages)| COLUMN_RANGE + pages.len() * PAGE_LOCATION_SIZE)
            .sum::<usize>();
    w.list(LIST + column_list, 1)?;
    w.list(column_list, column_count)?;
    for (first_element, pages) in columns {
        let page_range = COLUMN_RANGE + pages.len() * PAGE_LOCATION_SIZE;
        w.list(page_range, pages.len())?;
        for page in pages {
            w.u32((-(page.elements as i32)) as u32)?; // The sign bit announces the checksum
            w.u32(page.stored_bytes)?;
            w.u64(page.offset)?;
        }
        w.u64(first_element)?;
        w.u32(compression_settings)?;
    }
    w.finish()?;
    Ok(location)
}

const SCHEMA_EXTENSION: usize = RECORD + 4 * LIST;
const EXTRA_TYPE_INFO: usize = RECORD + 16;
const fn dictionary_size(bytes: usize) -> usize {
    if bytes == 0 {
        0
    } else {
        EXTRA_TYPE_INFO + bytes
    }
}

pub(super) const fn footer_size(groups: usize, dictionary_bytes: usize) -> usize {
    ENVELOPE
        + 16
        + SCHEMA_EXTENSION
        + dictionary_size(dictionary_bytes)
        + 2 * LIST
        + groups * GROUP_SIZE
}

pub(super) fn attribute_link_size(name: &[u8]) -> usize {
    RECORD + 20 + string_size(name)
}

pub(super) fn footer<'a, W: Write + Seek>(
    output: &mut Encoder<'_, W>,
    header_checksum: u64,
    groups: &[Group],
    dictionary: &[u8],
    links: impl ExactSizeIterator<Item = (&'a [u8], Blob)> + Clone,
) -> io::Result<Blob> {
    let link_bytes = links
        .clone()
        .map(|(name, _)| attribute_link_size(name))
        .sum::<usize>();
    let size = footer_size(groups.len(), dictionary.len()) + link_bytes;
    let (mut w, location) = Envelope::new(output, FOOTER, size)?;
    w.u64(0)?;
    w.u64(header_checksum)?;
    let extra = dictionary_size(dictionary.len());
    w.record(SCHEMA_EXTENSION + extra)?;
    for _ in 0..3 {
        w.list(LIST, 0)?;
    }
    w.list(LIST + extra, usize::from(extra != 0))?;
    if extra != 0 {
        w.record(extra)?;
        w.u32(0)?; // StreamerInfo content ID
        w.u32(0)?; // Dataset-wide dictionary, no single class version
        w.string(b"")?;
        w.string(dictionary)?;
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
    w.list(LIST + link_bytes, links.len())?;
    for (name, anchor) in links {
        w.record(attribute_link_size(name))?;
        w.u16(1)?;
        w.u16(0)?;
        w.u32(anchor.bytes)?; // Decoded anchor, including checksum.
        w.u32(anchor.bytes)?; // Stored anchor length, uncompressed.
        w.u64(anchor.offset)?;
        w.string(name)?;
    }
    w.finish()?;
    Ok(location)
}

pub(super) fn hidden_anchor<W: Write + Seek>(
    output: &mut Encoder<'_, W>,
    name: &[u8],
    header: Blob,
    footer: Blob,
) -> io::Result<Blob> {
    let key = output.pos;
    output.key(super::CLASS, name, b"", key, encode::BEGIN, ANCHOR_SIZE)?;
    let offset = output.pos;
    output.bytes(&anchor(header, footer))?;
    Ok(Blob {
        offset,
        bytes: ANCHOR_SIZE as u32,
    })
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

    fn decimal(&mut self, mut value: usize) -> io::Result<()> {
        let mut digits = [0; 20];
        let mut first = digits.len();
        while value > 0 {
            first -= 1;
            digits[first] = b'0' + (value % 10) as u8;
            value /= 10;
        }
        self.bytes(&digits[first..])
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
