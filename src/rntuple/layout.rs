use super::{
    RNTupleAliasColumn, RNTupleClusterGroup, RNTupleColumnId, RNTupleEnvelopeExtent, RNTupleField,
    RNTupleFieldId, RNTupleFieldRole, RNTuplePhysicalColumn, RNTupleVersion,
    attributes::AttributeLinks,
    columns::{ColumnRoutes, parse_aliases},
    wire::{self, Text, Wire},
};
use crate::{
    BudgetBuffer, Error, ErrorKind, MemoryBudget, RootFile, io::ByteSource, resources::BudgetArray,
};
use std::ops::Range;
use xxhash_rust::xxh3::xxh3_64;

pub(super) struct Anchor {
    pub(super) class_version: u16,
    pub(super) version: RNTupleVersion,
    pub(super) header: RNTupleEnvelopeExtent,
    pub(super) footer: RNTupleEnvelopeExtent,
    max_key_size: u64,
    key_start: u64,
    key_end: u64,
}

impl Anchor {
    pub(super) fn max_key_size(&self) -> u64 {
        self.max_key_size
    }

    pub(super) fn overlaps_metadata(&self, span: &Range<u64>) -> bool {
        (self.key_start < span.end && span.start < self.key_end)
            || self.header.overlaps_range(span)
            || self.footer.overlaps_range(span)
    }

    pub(super) fn parse<S: ByteSource>(
        file: &RootFile<S>,
        bytes: &[u8],
        offset: u64,
        occupied: Range<u64>,
    ) -> Result<Self, Error> {
        if bytes.len() < 78 {
            return Err(Error::new(
                ErrorKind::Malformed,
                "truncated RNTuple anchor",
                offset,
                bytes.len() as u64,
            ));
        }
        // The classic ROOT byte count excludes its own word and the trailing XXH3 checksum.
        let (body, checksum) = bytes.split_at(bytes.len() - 8);
        let mut root = crate::wire::Wire::new(body, offset);
        let (class_version, mut members) = root.frame_any()?;
        root.finish()?;
        if class_version < 2 {
            return Err(members.unsupported("unsupported RNTuple anchor class version"));
        }
        if xxh3_64(&body[6..]) != u64::from_be_bytes(checksum.try_into().unwrap()) {
            return Err(members.bad("RNTuple anchor checksum mismatch"));
        }
        let version = RNTupleVersion {
            epoch: members.u16()?,
            major: members.u16()?,
            minor: members.u16()?,
            patch: members.u16()?,
        };
        if version.epoch != 1 {
            return Err(members.unsupported("unsupported RNTuple format epoch"));
        }
        let mut extent = || -> Result<_, Error> {
            Ok(RNTupleEnvelopeExtent {
                offset: members.u64()?,
                stored_bytes: members.u64()?,
                decoded_bytes: members.u64()?,
            })
        };
        let anchor = Self {
            class_version,
            version,
            header: extent()?,
            footer: extent()?,
            max_key_size: members.u64()?,
            key_start: occupied.start,
            key_end: occupied.end,
        };
        anchor.validate_extent(file, anchor.header)?;
        anchor.validate_extent(file, anchor.footer)?;
        if anchor.header.overlaps(anchor.footer) {
            return Err(anchor.footer.error(
                ErrorKind::Malformed,
                "overlapping RNTuple header and footer",
            ));
        }
        Ok(anchor)
    }

    pub(super) fn validate_extent<S: ByteSource>(
        &self,
        file: &RootFile<S>,
        extent: RNTupleEnvelopeExtent,
    ) -> Result<(), Error> {
        extent.validate(file, self.max_key_size)?;
        if self.key_start < extent.end() && extent.offset < self.key_end {
            return Err(extent.error(ErrorKind::Malformed, "RNTuple envelope overlaps anchor key"));
        }
        Ok(())
    }
}

pub(super) struct StreamerInfo {
    bytes: BudgetBuffer,
    offset: u64,
    extent: RNTupleEnvelopeExtent,
}

impl StreamerInfo {
    pub(super) fn parse(self) -> Result<crate::SourceCatalog, Error> {
        crate::SourceCatalog::parse_streamed_list(self.bytes, self.offset)
            .map_err(|error| self.extent.attribute(error))
    }
}

pub(super) struct Header {
    pub(super) bytes: BudgetBuffer,
    pub(super) checksum: u64,
    pub(super) name: Text,
    pub(super) description: Text,
    pub(super) writer: Text,
    pub(super) fields: BudgetArray<Field>,
    pub(super) columns: BudgetArray<RNTuplePhysicalColumn>,
    pub(super) aliases: BudgetArray<RNTupleAliasColumn>,
    pub(super) routes: Option<ColumnRoutes>,
    pub(super) header_columns: usize,
    pub(super) footer_columns: BudgetArray<i64>,
    pub(super) streamer_info: Option<StreamerInfo>,
}

impl Header {
    pub(super) fn parse<S: ByteSource>(
        file: &RootFile<S>,
        extent: RNTupleEnvelopeExtent,
    ) -> Result<Self, Error> {
        let bytes = extent.read(file)?;
        let parse = || {
            let (mut wire, checksum) = Wire::envelope(bytes.as_slice(), extent, wire::HEADER)?;
            wire.zero_features()?;
            let name = wire.name()?;
            let description = wire.text()?;
            let writer = wire.text()?;
            let (fields, count) = wire.list(40)?;
            let fields = parse_fields(file, fields, count, &[], 0)?;
            validate_field_names(file, &wire, bytes.as_slice(), fields.as_slice())?;
            let (columns, count) = wire.list(20)?;
            let (columns, footer_columns) =
                parse_columns(file, columns, count, fields.as_slice(), None)?;
            let budget = file.memory_budget();
            let aliases = parse_aliases(&mut wire, &budget)?;
            let routes = ColumnRoutes::build(
                &budget,
                &wire,
                bytes.as_slice(),
                fields.as_slice(),
                columns.as_slice(),
                aliases.as_slice(),
            )?;
            let streamer_info = parse_extra_types(&mut wire, &budget, extent)?;
            Ok((
                checksum,
                name,
                description,
                writer,
                fields,
                columns,
                footer_columns,
                aliases,
                routes,
                streamer_info,
            ))
        };
        let (
            checksum,
            name,
            description,
            writer,
            fields,
            columns,
            footer_columns,
            aliases,
            routes,
            streamer_info,
        ) = parse().map_err(|error| extent.attribute(error))?;
        let header_columns = columns.as_slice().len();
        Ok(Self {
            bytes,
            checksum,
            name,
            description,
            writer,
            fields,
            columns,
            aliases,
            routes,
            header_columns,
            footer_columns,
            streamer_info,
        })
    }

    fn extend<S: ByteSource>(
        &mut self,
        file: &RootFile<S>,
        extension: &mut Wire<'_>,
        extent: RNTupleEnvelopeExtent,
    ) -> Result<(), Error> {
        let budget = file.memory_budget();
        let (fields, field_count) = extension.list(40)?;
        if field_count != 0 {
            // Only field text needs backing storage after footer discovery.
            let (fields, contents) = fields.localize();
            let base = self.bytes.len();
            let len = base
                .checked_add(contents.len())
                .ok_or_else(|| extension.bad("RNTuple schema text extent overflow"))?;
            self.fields = parse_fields(file, fields, field_count, self.fields.as_slice(), base)?;
            self.bytes.resize(len)?;
            self.bytes.as_mut_slice()[base..].copy_from_slice(contents);
            validate_field_names(
                file,
                extension,
                self.bytes.as_slice(),
                self.fields.as_slice(),
            )?;
        }
        let (columns, column_count) = extension.list(20)?;
        if column_count != 0 {
            (self.columns, self.footer_columns) = parse_columns(
                file,
                columns,
                column_count,
                self.fields.as_slice(),
                Some(self.columns.as_slice()),
            )?;
        }
        let aliases = parse_aliases(extension, &budget)?;
        let aliases_added = !aliases.as_slice().is_empty();
        if aliases_added {
            let original = self.aliases.as_slice();
            let mut merged = extended_array(
                &budget,
                extension,
                original,
                aliases.as_slice().len(),
                RNTupleAliasColumn::default(),
            )?;
            merged.as_mut_slice()[original.len()..].copy_from_slice(aliases.as_slice());
            self.aliases = merged;
        }
        if let Some(info) = parse_extra_types(extension, &budget, extent)? {
            self.streamer_info = Some(info);
        }
        if field_count != 0 || column_count != 0 || aliases_added {
            self.routes = None;
            self.routes = ColumnRoutes::build(
                &budget,
                extension,
                self.bytes.as_slice(),
                self.fields.as_slice(),
                self.columns.as_slice(),
                self.aliases.as_slice(),
            )?;
        }
        Ok(())
    }

    pub(super) fn footer_first(&self, column: usize) -> Option<i64> {
        self.footer_columns
            .as_slice()
            .get(column.checked_sub(self.header_columns)?)
            .copied()
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Field {
    pub(super) id: RNTupleFieldId,
    pub(super) parent: Option<RNTupleFieldId>,
    pub(super) role: RNTupleFieldRole,
    pub(super) projection: Option<RNTupleFieldId>,
    pub(super) name: Text,
    pub(super) type_name: Text,
    type_alias: Text,
    description: Text,
    field_version: u32,
    type_version: u32,
    pub(super) repetitions: Option<u64>,
    type_checksum: Option<u32>,
}

impl Field {
    pub(super) fn streamed_metadata(self, bytes: &[u8]) -> Option<crate::MetadataClass<'_>> {
        if self.role != RNTupleFieldRole::Streamer
            || self.field_version != 0
            || self.repetitions.is_some()
        {
            return None;
        }
        let version = u16::try_from(self.type_version).ok()?;
        (1..0x4000)
            .contains(&version)
            .then_some(crate::MetadataClass {
                name: self.type_name.bytes(bytes),
                version,
                checksum: self.type_checksum,
            })
    }

    pub(super) fn is_plain_v0(self) -> bool {
        self.role == RNTupleFieldRole::Plain && self.field_version == 0 && self.type_version == 0
    }

    pub(super) fn is_composite_v0(self, role: RNTupleFieldRole) -> bool {
        self.role == role
            && self.field_version == 0
            && self.type_version == 0
            && self.repetitions.is_none()
    }

    pub(super) fn view(self, bytes: &[u8]) -> RNTupleField<'_> {
        RNTupleField {
            id: self.id,
            parent: self.parent,
            role: self.role,
            name: self.name.get(bytes),
            type_name: self.type_name.get(bytes),
            type_alias: self.type_alias.get(bytes),
            description: self.description.get(bytes),
            field_version: self.field_version,
            type_version: self.type_version,
            repetitions: self.repetitions,
            type_checksum: self.type_checksum,
        }
    }

    fn parse(wire: &mut Wire<'_>, id: u32, text_base: usize) -> Result<Self, Error> {
        let field_version = wire.u32()?;
        let type_version = wire.u32()?;
        let parent = wire.u32()?;
        // The stored self reference denotes the implicit root of the schema.
        if parent > id {
            return Err(wire.bad("RNTuple field parent must precede the child"));
        }
        let role = match wire.u16()? {
            0 => RNTupleFieldRole::Plain,
            1 => RNTupleFieldRole::Collection,
            2 => RNTupleFieldRole::Record,
            3 => RNTupleFieldRole::Variant,
            4 => RNTupleFieldRole::Streamer,
            value => RNTupleFieldRole::Unknown(value),
        };
        let flags = wire.u16()?;
        if flags & 0x08 != 0 {
            return Err(wire.unsupported("RNTuple SoA fields are unsupported"));
        }
        let name = wire.name()?.rebase(text_base);
        let type_name = wire.text()?.rebase(text_base);
        let type_alias = wire.text()?.rebase(text_base);
        let description = wire.text()?.rebase(text_base);
        let repetitions = (flags & 0x01 != 0).then(|| wire.u64()).transpose()?;
        let projection = (flags & 0x02 != 0).then(|| wire.u32()).transpose()?;
        if projection.is_some_and(|source| source >= id) {
            return Err(wire.bad("RNTuple projection source must precede the projected field"));
        }
        let type_checksum = (flags & 0x04 != 0).then(|| wire.u32()).transpose()?;
        Ok(Self {
            id: RNTupleFieldId(id),
            parent: (parent != id).then_some(RNTupleFieldId(parent)),
            role,
            projection: projection.map(RNTupleFieldId),
            name,
            type_name,
            type_alias,
            description,
            field_version,
            type_version,
            repetitions,
            type_checksum,
        })
    }
}

fn parse_fields<S: ByteSource>(
    file: &RootFile<S>,
    mut list: Wire<'_>,
    count: usize,
    original: &[Field],
    text_base: usize,
) -> Result<BudgetArray<Field>, Error> {
    let budget = file.memory_budget();
    let mut fields = extended_array(&budget, &list, original, count, Field::default())?;
    for (index, field) in fields
        .as_mut_slice()
        .iter_mut()
        .enumerate()
        .skip(original.len())
    {
        file.check_cancelled("parsing RNTuple fields", list.offset())?;
        *field = Field::parse(&mut list.record()?, index as u32, text_base)?;
    }
    Ok(fields)
}

fn validate_field_names<S: ByteSource>(
    file: &RootFile<S>,
    wire: &Wire<'_>,
    bytes: &[u8],
    fields: &[Field],
) -> Result<(), Error> {
    let budget = file.memory_budget();
    // Order a charged scratch array by sibling name without changing field IDs.
    let name_key = |index: usize| {
        let field = fields[index];
        (
            field.parent.map(RNTupleFieldId::index),
            field.name.bytes(bytes),
        )
    };
    let mut order = BudgetArray::filled(&budget, fields.len(), 0usize, wire.offset())?;
    for (index, slot) in order.as_mut_slice().iter_mut().enumerate() {
        *slot = index;
    }
    order
        .as_mut_slice()
        .sort_unstable_by_key(|index| name_key(*index));
    if order
        .as_slice()
        .windows(2)
        .any(|pair| name_key(pair[0]) == name_key(pair[1]))
    {
        return Err(wire.bad("duplicate RNTuple sibling field name"));
    }
    Ok(())
}

fn parse_columns<S: ByteSource>(
    file: &RootFile<S>,
    mut list: Wire<'_>,
    count: usize,
    fields: &[Field],
    original: Option<&[RNTuplePhysicalColumn]>,
) -> Result<(BudgetArray<RNTuplePhysicalColumn>, BudgetArray<i64>), Error> {
    let budget = file.memory_budget();
    let existing = original.unwrap_or_default();
    let mut columns = extended_array(
        &budget,
        &list,
        existing,
        count,
        RNTuplePhysicalColumn::default(),
    )?;
    let mut first_elements = BudgetArray::filled(
        &budget,
        if original.is_some() { count } else { 0 },
        0,
        list.offset(),
    )?;
    for (index, column) in columns
        .as_mut_slice()
        .iter_mut()
        .enumerate()
        .skip(existing.len())
    {
        file.check_cancelled("parsing RNTuple columns", list.offset())?;
        let mut record = list.record()?;
        let type_code = record.u16()?;
        let bits_on_storage = record.u16()?;
        let field = record.u32()?;
        let flags = record.u16()?;
        let representation_index = record.u16()?;
        if field as usize >= fields.len() {
            return Err(record.bad("RNTuple column has an invalid field ID"));
        }
        if flags & 0x02 != 0 {
            return Err(record.unsupported("RNTuple range-qualified columns are unsupported"));
        }
        if flags & 0x01 != 0 {
            if original.is_none() {
                return Err(record.unsupported("RNTuple deferred columns require a footer schema"));
            }
            let first = record.u64()? as i64;
            if first == 0 || first == i64::MIN {
                return Err(record.bad("invalid RNTuple deferred first element"));
            }
            if first > 0 {
                let mut parent = fields[field as usize].parent;
                while let Some(id) = parent {
                    let ancestor = fields[id.index() as usize];
                    if matches!(
                        ancestor.role,
                        RNTupleFieldRole::Collection | RNTupleFieldRole::Variant
                    ) {
                        return Err(
                            record.unsupported("RNTuple nested deferred columns are unsupported")
                        );
                    }
                    parent = ancestor.parent;
                }
            }
            first_elements.as_mut_slice()[index - existing.len()] = first;
        }
        if !valid_column_width(type_code, bits_on_storage) {
            return Err(record.bad("RNTuple column width does not match its encoding"));
        }
        *column = RNTuplePhysicalColumn {
            id: RNTupleColumnId(index as u32),
            field: RNTupleFieldId(field),
            type_code,
            bits_on_storage,
            representation_index,
        };
    }
    Ok((columns, first_elements))
}

fn extended_array<T: Copy>(
    budget: &MemoryBudget,
    wire: &Wire<'_>,
    original: &[T],
    extra: usize,
    default: T,
) -> Result<BudgetArray<T>, Error> {
    let count = original
        .len()
        .checked_add(extra)
        .filter(|&count| u32::try_from(count).is_ok())
        .ok_or_else(|| wire.bad("RNTuple schema ordinal overflow"))?;
    let mut result = BudgetArray::filled(budget, count, default, wire.offset())?;
    result.as_mut_slice()[..original.len()].copy_from_slice(original);
    Ok(result)
}

fn parse_extra_types(
    wire: &mut Wire<'_>,
    budget: &MemoryBudget,
    extent: RNTupleEnvelopeExtent,
) -> Result<Option<StreamerInfo>, Error> {
    let (mut types, count) = wire.list(20)?;
    let mut streamer_info = None;
    for _ in 0..count {
        let mut record = types.record()?;
        let content_id = record.u32()?;
        let version = record.u32()?;
        let name = record.text()?;
        if content_id == 0 {
            let offset = record.offset() + 4;
            let bytes = record.length_prefixed()?;
            if version == 0 && name.is_empty() {
                if streamer_info.is_some() {
                    return Err(record.bad("duplicate RNTuple StreamerInfo metadata"));
                }
                let mut info = budget.allocate_at(bytes.len(), "RNTuple StreamerInfo", offset)?;
                info.as_mut_slice().copy_from_slice(bytes);
                streamer_info = Some(StreamerInfo {
                    bytes: info,
                    offset,
                    extent,
                });
            }
        }
    }
    Ok(streamer_info)
}

fn valid_column_width(kind: u16, bits: u16) -> bool {
    const FIXED_WIDTHS: [u16; 28] = [
        1, 8, 8, 8, 8, 16, 16, 32, 32, 64, 64, 16, 32, 64, 32, 64, 96, 16, 16, 32, 32, 64, 64, 16,
        32, 64, 32, 64,
    ];
    match kind {
        0x1c => (10..=31).contains(&bits),
        0x1d => (1..=32).contains(&bits),
        _ => FIXED_WIDTHS
            .get(kind as usize)
            .is_none_or(|&width| bits == width),
    }
}

pub(super) struct Groups {
    pub(super) groups: BudgetArray<RNTupleClusterGroup>,
    pub(super) metadata_extents: BudgetArray<RNTupleEnvelopeExtent>,
    pub(super) attributes: Option<AttributeLinks>,
}

pub(super) fn cluster_groups<S: ByteSource>(
    file: &RootFile<S>,
    anchor: &Anchor,
    header: &mut Header,
    allow_attributes: bool,
) -> Result<(Groups, u64), Error> {
    let footer = anchor.footer.read(file)?;
    parse_footer(file, anchor, footer.as_slice(), header, allow_attributes)
        .map_err(|error| anchor.footer.attribute(error))
}

fn parse_footer<S: ByteSource>(
    file: &RootFile<S>,
    anchor: &Anchor,
    footer: &[u8],
    header: &mut Header,
    allow_attributes: bool,
) -> Result<(Groups, u64), Error> {
    let (mut wire, _) = Wire::envelope(footer, anchor.footer, wire::FOOTER)?;
    wire.zero_features()?;
    wire.associate(header.checksum)?;
    let mut extension = wire.record()?;
    if extension.remaining() != 0 {
        header.extend(file, &mut extension, anchor.footer)?;
    }
    let (mut list, count) = wire.list(48)?;
    let budget = file.memory_budget();
    let mut groups = BudgetArray::filled(
        &budget,
        count,
        RNTupleClusterGroup::default(),
        list.offset(),
    )?;
    let mut entries = 0u64;
    for group in groups.as_mut_slice() {
        file.check_cancelled("parsing RNTuple cluster groups", list.offset())?;
        let mut record = list.record()?;
        let first_entry = record.u64()?;
        let entry_span = record.u64()?;
        let clusters = record.u32()?;
        let decoded_bytes = record.u64()?;
        let stored_bytes = record.u32()? as i32;
        if stored_bytes < 0 {
            return Err(record.unsupported("extended RNTuple page-list locator is unsupported"));
        }
        let page_list = RNTupleEnvelopeExtent {
            offset: record.u64()?,
            stored_bytes: stored_bytes as u64,
            decoded_bytes,
        };
        anchor.validate_extent(file, page_list)?;
        if page_list.overlaps(anchor.header) || page_list.overlaps(anchor.footer) {
            return Err(record.bad("RNTuple page list overlaps header or footer"));
        }
        // ROOT writes one empty group when finalizing an unused attribute set.
        let empty_attribute_group = !allow_attributes && count == 1 && entry_span == 0;
        if first_entry != entries
            || (clusters == 0 && !empty_attribute_group)
            || entry_span < u64::from(clusters)
        {
            return Err(record.bad("inconsistent RNTuple cluster group entry range"));
        }
        entries = entries
            .checked_add(entry_span)
            .ok_or_else(|| record.bad("RNTuple entry range overflow"))?;
        *group = RNTupleClusterGroup {
            first_entry,
            entry_span,
            clusters,
            page_list,
        };
    }
    let attributes = if wire.remaining() == 0 {
        None
    } else {
        AttributeLinks::parse(file, anchor, &mut wire, allow_attributes)?
    };
    let links = attributes.iter().flat_map(AttributeLinks::anchors);
    let extent_count = count
        .checked_add(attributes.as_ref().map_or(0, AttributeLinks::len))
        .ok_or_else(|| wire.bad("RNTuple metadata inventory overflow"))?;
    let mut ranges = BudgetArray::filled(
        &budget,
        extent_count,
        RNTupleEnvelopeExtent::default(),
        list.offset(),
    )?;
    for (extent, location) in ranges.as_mut_slice().iter_mut().zip(
        groups
            .as_slice()
            .iter()
            .map(|group| group.page_list)
            .chain(links),
    ) {
        *extent = location;
    }
    ranges
        .as_mut_slice()
        .sort_unstable_by_key(|extent| extent.offset);
    if let Some(pair) = ranges
        .as_slice()
        .windows(2)
        .find(|pair| pair[0].overlaps(pair[1]))
    {
        return Err(pair[1].error(
            ErrorKind::Malformed,
            if attributes.is_some() {
                "overlapping RNTuple page lists or attribute anchors"
            } else {
                "overlapping RNTuple page-list envelopes"
            },
        ));
    }
    Ok((
        Groups {
            groups,
            metadata_extents: ranges,
            attributes,
        },
        entries,
    ))
}
