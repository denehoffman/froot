//! RNTuple fields, attributes, projections, skims and writers.
//!
//! Start with [`RNTuple::field`], [`RNTuple::rows`] or [`RNTuple::batches`].
//! Use [`create_rntuple`](crate::PathWriter::create_rntuple) to write selected rows.

pub use crate::writer::{
    RNTupleFieldTarget, RNTupleHandle, RNTupleInput, RNTupleSkim, RNTupleVariantTag,
    RNTupleWriteField, RNTupleWriteOptions, RNTupleWriteTarget, RNTupleWriter,
};

mod attributes;
mod cache;
mod columns;
mod composites;
mod everyday;
mod index;
mod layout;
pub(crate) mod native;
mod pages;
mod parallel;
mod projection;
mod read;
mod read_schema;
mod strings;
mod wire;

use crate::resources::BudgetArray;
use crate::{BudgetBuffer, Error, KeyDescriptor, RootFile, Schema, io::ByteSource};
use attributes::AttributeLinks;
pub use attributes::{
    RNTupleAttributeBatch, RNTupleAttributeMatch, RNTupleAttributeQuery, RNTupleAttributeReader,
    RNTupleAttributeRelation, RNTupleAttributeSet, RNTupleAttributeSetDescriptor,
    RNTupleEntryRange,
};
pub use everyday::{RNTupleBatch, RNTupleBatches, RNTupleFieldScan, RNTupleSelection};
use layout::{Anchor, Header, cluster_groups};
use pages::validate_page_list;
pub use read::{RNTupleBatchReader, RNTuplePreparedRead};
use read_schema::ReadSchema;

pub(crate) const HEADER: u16 = 1;
pub(crate) const FOOTER: u16 = 2;
pub(crate) const PAGE_LIST: u16 = 3;
pub(crate) const BYTE_COLUMN: u16 = 0x01;
pub(crate) const CHAR_COLUMN: u16 = 2;
pub(crate) const INDEX32_COLUMN: u16 = 0x0e;
pub(crate) const INDEX64_COLUMN: u16 = 0x0f;
pub(crate) const SWITCH_COLUMN: u16 = 0x10;
pub(crate) const MAX_VARIANT_CASES: usize = 125;

pub(crate) fn variant_child_name(index: usize, buffer: &mut [u8; 4]) -> &[u8] {
    let mut remaining = index;
    let mut pos = buffer.len();
    loop {
        pos -= 1;
        buffer[pos] = b'0' + (remaining % 10) as u8;
        remaining /= 10;
        if remaining == 0 {
            buffer[pos - 1] = b'_';
            return &buffer[pos - 1..];
        }
    }
}

pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '.' | ' ' | '\\' | '/'))
}

/// Operations supported for an RNTuple in the opened file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RNTupleCapabilities {
    pub discover: bool,
    pub read: bool,
    /// Write access through this opened handle. New files use `crate::RNTupleWriter`.
    pub write: bool,
}

/// RNTuple binary format version. The ROOT key's anchor class is versioned separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RNTupleVersion {
    pub epoch: u16,
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
}

/// A physical envelope location in the owning file and its decoded byte length.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RNTupleEnvelopeExtent {
    pub offset: u64,
    pub stored_bytes: u64,
    pub decoded_bytes: u64,
}

/// ROOT class and version supported by the RNTuple streamed-field transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RNTupleStreamedClass {
    /// TLorentzVector class version 4.
    TLorentzVector,
    /// TVector3 class version 3.
    TVector3,
}

impl RNTupleStreamedClass {
    pub(crate) const ALL: [Self; 2] = [Self::TLorentzVector, Self::TVector3];

    pub(crate) fn from_descriptor(
        name: &[u8],
        version: u32,
        checksum: Option<u32>,
    ) -> Option<Self> {
        Self::ALL.into_iter().find(|class| {
            name == class.name()
                && version == u32::from(class.version())
                && checksum == Some(class.checksum())
        })
    }

    pub(crate) const fn name(self) -> &'static [u8] {
        match self {
            Self::TLorentzVector => b"TLorentzVector",
            Self::TVector3 => b"TVector3",
        }
    }

    pub(crate) const fn version(self) -> u16 {
        match self {
            Self::TLorentzVector => 4,
            Self::TVector3 => 3,
        }
    }

    pub(crate) const fn checksum(self) -> u32 {
        match self {
            Self::TLorentzVector => 0xe3dec1a1,
            Self::TVector3 => 0xabb6be1e,
        }
    }
}

/// Ordinal in this RNTuple's on-disk field list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct RNTupleFieldId(pub(crate) u32);

impl RNTupleFieldId {
    pub fn index(self) -> u32 {
        self.0
    }
}

/// Ordinal in this RNTuple's on-disk physical column list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct RNTupleColumnId(pub(crate) u32);

impl RNTupleColumnId {
    pub fn index(self) -> u32 {
        self.0
    }
}

/// The structural role recorded for a field in the RNTuple descriptor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RNTupleFieldRole {
    #[default]
    Plain,
    Collection,
    Record,
    Variant,
    Streamer,
    Unknown(u16),
}

/// An on-disk field record. Top-level fields have no parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RNTupleField<'a> {
    pub id: RNTupleFieldId,
    pub parent: Option<RNTupleFieldId>,
    pub role: RNTupleFieldRole,
    pub name: &'a str,
    pub type_name: &'a str,
    pub type_alias: &'a str,
    pub description: &'a str,
    pub field_version: u32,
    pub type_version: u32,
    pub repetitions: Option<u64>,
    pub type_checksum: Option<u32>,
}

/// The on-disk encoding of a physical column and its field association.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RNTuplePhysicalColumn {
    pub id: RNTupleColumnId,
    pub field: RNTupleFieldId,
    /// The binary format's encoding number, including unfamiliar type codes.
    pub type_code: u16,
    pub bits_on_storage: u16,
    pub representation_index: u16,
}

/// A projected field's reference to an existing physical column.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RNTupleAliasColumn {
    pub field: RNTupleFieldId,
    pub physical: RNTupleColumnId,
}

/// A cluster group's global entry range and its physical page-list extent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RNTupleClusterGroup {
    pub first_entry: u64,
    pub entry_span: u64,
    pub clusters: u32,
    pub page_list: RNTupleEnvelopeExtent,
}

/// Finalized RNTuple metadata tied to the file that supplied the anchor key.
/// Metadata buffers are retained under the file owner's memory budget.
pub struct RNTuple<'a, S> {
    file: &'a RootFile<S>,
    directory_offset: u64,
    key_offset: u64,
    key_cycle: i16,
    key_name: BudgetBuffer,
    anchor: Anchor,
    header: Header,
    read_schema: ReadSchema,
    groups: BudgetArray<RNTupleClusterGroup>,
    metadata_extents: BudgetArray<RNTupleEnvelopeExtent>,
    attributes: Option<AttributeLinks>,
    entries: u64,
}

/// Inputs needed to validate and fetch pages before or after schema binding.
struct PageSource<'a, S> {
    file: &'a RootFile<S>,
    anchor: &'a Anchor,
    header: &'a Header,
    groups: &'a [RNTupleClusterGroup],
    metadata_extents: &'a [RNTupleEnvelopeExtent],
    key_offset: u64,
    fetch: Option<&'a parallel::PageFetch<S>>,
}

fn groups_for(
    groups: &[RNTupleClusterGroup],
    entries: std::ops::Range<u64>,
) -> impl Iterator<Item = &RNTupleClusterGroup> {
    let first =
        groups.partition_point(|group| group.first_entry + group.entry_span <= entries.start);
    groups[first..]
        .iter()
        .take_while(move |group| group.first_entry < entries.end)
}

impl<S: ByteSource> RNTuple<'_, S> {
    pub fn source(&self) -> &S {
        self.file.source()
    }

    pub fn key_offset(&self) -> u64 {
        self.key_offset
    }

    pub fn key_cycle(&self) -> i16 {
        self.key_cycle
    }

    pub fn directory_offset(&self) -> u64 {
        self.directory_offset
    }

    /// The literal name in the ROOT key directory.
    pub fn key_name(&self) -> &[u8] {
        self.key_name.as_slice()
    }

    /// The name stored in the RNTuple header.
    pub fn name(&self) -> &str {
        self.header.name.get(self.header.bytes.as_slice())
    }

    pub fn description(&self) -> &str {
        self.header.description.get(self.header.bytes.as_slice())
    }

    pub fn writer_identifier(&self) -> &str {
        self.header.writer.get(self.header.bytes.as_slice())
    }

    pub fn version(&self) -> RNTupleVersion {
        self.anchor.version
    }

    pub fn anchor_class_version(&self) -> u16 {
        self.anchor.class_version
    }

    pub fn header(&self) -> RNTupleEnvelopeExtent {
        self.anchor.header
    }

    pub fn footer(&self) -> RNTupleEnvelopeExtent {
        self.anchor.footer
    }

    pub fn capabilities(&self) -> RNTupleCapabilities {
        RNTupleCapabilities {
            discover: true,
            read: self.read_schema.has_readable_fields(),
            write: false,
        }
    }

    pub fn entries(&self) -> u64 {
        self.entries
    }

    /// Top-level fields and their currently supported logical shapes.
    pub fn schema(&self) -> &Schema {
        &self.read_schema.schema
    }

    pub fn fields(&self) -> impl ExactSizeIterator<Item = RNTupleField<'_>> {
        let bytes = self.header.bytes.as_slice();
        self.header
            .fields
            .as_slice()
            .iter()
            .map(move |field| field.view(bytes))
    }

    pub fn physical_columns(&self) -> &[RNTuplePhysicalColumn] {
        self.header.columns.as_slice()
    }

    pub fn alias_columns(&self) -> &[RNTupleAliasColumn] {
        self.header.aliases.as_slice()
    }

    /// Source field ID of a stored projection in this RNTuple.
    pub fn projection_source(&self, field: RNTupleFieldId) -> Option<RNTupleFieldId> {
        self.header
            .fields
            .as_slice()
            .get(field.index() as usize)?
            .projection
    }

    pub fn cluster_groups(&self) -> &[RNTupleClusterGroup] {
        self.groups.as_slice()
    }

    fn groups_for(
        &self,
        entries: std::ops::Range<u64>,
    ) -> impl Iterator<Item = &RNTupleClusterGroup> {
        groups_for(self.groups.as_slice(), entries)
    }

    fn page_source(&self) -> PageSource<'_, S> {
        PageSource {
            file: self.file,
            anchor: &self.anchor,
            header: &self.header,
            groups: self.groups.as_slice(),
            metadata_extents: self.metadata_extents.as_slice(),
            key_offset: self.key_offset,
            fetch: None,
        }
    }
}

pub(crate) fn open<'a, S: ByteSource>(
    file: &'a RootFile<S>,
    directory_offset: u64,
    key: &KeyDescriptor<'_>,
    registry: Option<&crate::DecoderRegistry>,
) -> Result<RNTuple<'a, S>, Error> {
    let payload = file.payload_in(key, b"ROOT::RNTuple", directory_offset)?;
    let anchor = Anchor::parse(
        file,
        payload.as_slice(),
        key.offset() + u64::from(key.key_bytes()),
        key.offset()..key.offset() + u64::from(key.record_bytes()),
    )
    .map_err(|error| key.attribute_payload_error(error))?;
    drop(payload);
    open_dataset(
        file,
        anchor,
        DatasetOrigin {
            directory_offset,
            key_offset: key.offset(),
            key_cycle: key.cycle(),
            name: key.name(),
            allow_attributes: true,
        },
        registry,
    )
}

struct DatasetOrigin<'a> {
    directory_offset: u64,
    key_offset: u64,
    key_cycle: i16,
    name: &'a [u8],
    allow_attributes: bool,
}

fn open_dataset<'a, S: ByteSource>(
    file: &'a RootFile<S>,
    anchor: Anchor,
    origin: DatasetOrigin<'_>,
    registry: Option<&crate::DecoderRegistry>,
) -> Result<RNTuple<'a, S>, Error> {
    let mut header = Header::parse(file, anchor.header)?;
    let (groups, entries) = cluster_groups(file, &anchor, &mut header, origin.allow_attributes)?;
    let attribute_user = (!origin.allow_attributes)
        .then(|| attributes::validate_schema(&header, &anchor))
        .transpose()?;
    for group in groups.groups.as_slice() {
        validate_page_list(file, group, &header)?;
    }
    let streamer_info = header.streamer_info.take();
    let pages = PageSource {
        file,
        anchor: &anchor,
        header: &header,
        groups: groups.groups.as_slice(),
        metadata_extents: groups.metadata_extents.as_slice(),
        key_offset: origin.key_offset,
        fetch: None,
    };
    let read_schema = ReadSchema::build(&pages, streamer_info, entries, registry, attribute_user)?;
    file.check_cancelled("completing RNTuple discovery", origin.key_offset)?;
    let mut key_name =
        file.memory_budget()
            .allocate_at(origin.name.len(), "RNTuple name", origin.key_offset)?;
    key_name.as_mut_slice().copy_from_slice(origin.name);
    Ok(RNTuple {
        file,
        directory_offset: origin.directory_offset,
        key_offset: origin.key_offset,
        key_cycle: origin.key_cycle,
        key_name,
        anchor,
        header,
        read_schema,
        groups: groups.groups,
        metadata_extents: groups.metadata_extents,
        attributes: groups.attributes,
        entries,
    })
}
