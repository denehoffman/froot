use super::{
    RNTupleClusterGroup, RNTupleColumnId, RNTupleEnvelopeExtent, RNTupleField, RNTupleFieldId,
    RNTupleFieldRole, RNTuplePhysicalColumn, RNTupleVersion,
    wire::{self, Text, Wire},
};
use crate::{
    BudgetBuffer, Error, ErrorKind, KeyDescriptor, RootFile, io::ByteSource, resources::BudgetArray,
};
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
    pub(super) fn parse<S: ByteSource>(
        file: &RootFile<S>,
        key: KeyDescriptor<'_>,
        bytes: &[u8],
    ) -> Result<Self, Error> {
        let offset = key.offset() + u64::from(key.key_bytes());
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
            key_start: key.offset(),
            key_end: key.offset() + u64::from(key.record_bytes()),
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

    fn validate_extent<S: ByteSource>(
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

pub(super) struct Header {
    pub(super) bytes: BudgetBuffer,
    pub(super) checksum: u64,
    pub(super) name: Text,
    pub(super) description: Text,
    pub(super) writer: Text,
    pub(super) fields: BudgetArray<Field>,
    pub(super) columns: BudgetArray<RNTuplePhysicalColumn>,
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
            let fields = parse_fields(file, &mut wire, bytes.as_slice())?;
            let columns = parse_columns(file, &mut wire, fields.as_slice().len())?;
            let (aliases, count) = wire.list(8)?;
            if count != 0 {
                return Err(aliases.unsupported("RNTuple alias columns are unsupported"));
            }
            let (mut extra_types, count) = wire.list(20)?;
            for _ in 0..count {
                let mut record = extra_types.record()?;
                let content_id = record.u32()?;
                record.u32()?; // Type version
                record.text()?; // Type name
                if content_id == 0 {
                    record.length_prefixed()?; // Opaque ROOT StreamerInfo bytes
                }
            }
            Ok((checksum, name, description, writer, fields, columns))
        };
        let (checksum, name, description, writer, fields, columns) =
            parse().map_err(|error| extent.attribute(error))?;
        Ok(Self {
            bytes,
            checksum,
            name,
            description,
            writer,
            fields,
            columns,
        })
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Field {
    id: RNTupleFieldId,
    parent: Option<RNTupleFieldId>,
    role: RNTupleFieldRole,
    name: Text,
    type_name: Text,
    type_alias: Text,
    description: Text,
    field_version: u32,
    type_version: u32,
    repetitions: Option<u64>,
    type_checksum: Option<u32>,
}

impl Field {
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

    fn parse(wire: &mut Wire<'_>, id: u32) -> Result<Self, Error> {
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
        if flags & 0x0a != 0 {
            return Err(wire.unsupported("RNTuple projected and SoA fields are unsupported"));
        }
        let name = wire.name()?;
        let type_name = wire.text()?;
        let type_alias = wire.text()?;
        let description = wire.text()?;
        let repetitions = (flags & 0x01 != 0).then(|| wire.u64()).transpose()?;
        let type_checksum = (flags & 0x04 != 0).then(|| wire.u32()).transpose()?;
        Ok(Self {
            id: RNTupleFieldId(id),
            parent: (parent != id).then_some(RNTupleFieldId(parent)),
            role,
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
    wire: &mut Wire<'_>,
    bytes: &[u8],
) -> Result<BudgetArray<Field>, Error> {
    let (mut list, count) = wire.list(40)?;
    let budget = file.memory_budget();
    let mut fields = BudgetArray::filled(&budget, count, Field::default(), list.offset())?;
    for (index, field) in fields.as_mut_slice().iter_mut().enumerate() {
        file.check_cancelled("parsing RNTuple fields", list.offset())?;
        *field = Field::parse(&mut list.record()?, index as u32)?;
    }

    // Order a charged scratch array by sibling name without changing field IDs.
    let fields_by_id = fields.as_slice();
    let name_key = |index: usize| {
        let field = fields_by_id[index];
        (
            field.parent.map(RNTupleFieldId::index),
            field.name.bytes(bytes),
        )
    };
    let mut order = BudgetArray::filled(&budget, count, 0usize, list.offset())?;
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
        return Err(list.bad("duplicate RNTuple sibling field name"));
    }
    Ok(fields)
}

fn parse_columns<S: ByteSource>(
    file: &RootFile<S>,
    wire: &mut Wire<'_>,
    fields: usize,
) -> Result<BudgetArray<RNTuplePhysicalColumn>, Error> {
    let (mut list, count) = wire.list(20)?;
    let mut columns = BudgetArray::filled(
        &file.memory_budget(),
        count,
        RNTuplePhysicalColumn::default(),
        list.offset(),
    )?;
    for (index, column) in columns.as_mut_slice().iter_mut().enumerate() {
        file.check_cancelled("parsing RNTuple columns", list.offset())?;
        let mut record = list.record()?;
        let type_code = record.u16()?;
        let bits_on_storage = record.u16()?;
        let field = record.u32()?;
        let flags = record.u16()?;
        let representation_index = record.u16()?;
        if field as usize >= fields {
            return Err(record.bad("RNTuple column has an invalid field ID"));
        }
        if flags & 0x03 != 0 {
            return Err(
                record.unsupported("RNTuple deferred or range-qualified columns are unsupported")
            );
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
    Ok(columns)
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

pub(super) fn cluster_groups<S: ByteSource>(
    file: &RootFile<S>,
    anchor: &Anchor,
    header_checksum: u64,
) -> Result<(BudgetArray<RNTupleClusterGroup>, u64), Error> {
    let footer = anchor.footer.read(file)?;
    parse_footer(file, anchor, footer.as_slice(), header_checksum)
        .map_err(|error| anchor.footer.attribute(error))
}

fn parse_footer<S: ByteSource>(
    file: &RootFile<S>,
    anchor: &Anchor,
    footer: &[u8],
    header_checksum: u64,
) -> Result<(BudgetArray<RNTupleClusterGroup>, u64), Error> {
    let (mut wire, _) = Wire::envelope(footer, anchor.footer, wire::FOOTER)?;
    wire.zero_features()?;
    wire.associate(header_checksum)?;
    let mut extension = wire.record()?;
    if extension.remaining() != 0 {
        // Producers write either an empty record or four schema lists.
        for _ in 0..4 {
            if extension.list(8)?.1 != 0 {
                return Err(
                    extension.unsupported("RNTuple footer schema additions are unsupported")
                );
            }
        }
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
        if first_entry != entries || clusters == 0 || entry_span < u64::from(clusters) {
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
    if wire.remaining() != 0 && wire.list(8)?.1 != 0 {
        return Err(wire.unsupported("RNTuple linked attributes are unsupported"));
    }

    let mut ranges = BudgetArray::filled(
        &budget,
        count,
        RNTupleEnvelopeExtent::default(),
        list.offset(),
    )?;
    for (extent, group) in ranges.as_mut_slice().iter_mut().zip(groups.as_slice()) {
        *extent = group.page_list;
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
            "overlapping RNTuple page-list envelopes",
        ));
    }
    Ok((groups, entries))
}

pub(super) fn validate_page_list<S: ByteSource>(
    file: &RootFile<S>,
    group: &RNTupleClusterGroup,
    header: &Header,
) -> Result<(), Error> {
    let extent = group.page_list;
    let bytes = extent.read(file)?;
    let validate = || {
        let (mut wire, _) = Wire::envelope(bytes.as_slice(), extent, wire::PAGE_LIST)?;
        wire.associate(header.checksum)?;
        let (mut summaries, count) = wire.list(24)?;
        if count != group.clusters as usize {
            return Err(summaries.bad("RNTuple cluster summary count differs from its group"));
        }
        let mut entry = group.first_entry;
        for _ in 0..count {
            file.check_cancelled("parsing RNTuple cluster summaries", summaries.offset())?;
            let mut summary = summaries.record()?;
            let first = summary.u64()?;
            let word = summary.u64()?;
            if word & (1 << 56) != 0 {
                return Err(summary.unsupported("RNTuple sharded clusters are unsupported"));
            }
            let size = word & ((1 << 56) - 1);
            if first != entry || size == 0 {
                return Err(summary.bad("inconsistent RNTuple cluster entry range"));
            }
            entry = entry
                .checked_add(size)
                .ok_or_else(|| summary.bad("RNTuple cluster entry range overflow"))?;
        }
        if entry - group.first_entry != group.entry_span {
            return Err(summaries.bad("RNTuple cluster entry ranges differ from their group"));
        }

        // Check the two levels of page-list framing and their associations.
        // Individual page locations and column element coordinates are data-reader concerns.
        let (mut locations, clusters) = wire.list(12)?;
        if clusters != count {
            return Err(locations.bad("RNTuple cluster location count differs from its group"));
        }
        for _ in 0..clusters {
            file.check_cancelled("parsing RNTuple cluster locations", locations.offset())?;
            let (mut columns, column_count) = locations.list(12)?;
            if column_count != header.columns.as_slice().len() {
                return Err(columns.bad("RNTuple cluster column count differs from its header"));
            }
            for _ in 0..column_count {
                let (pages, _) = columns.list(4)?;
                if pages.remaining() < 8 {
                    return Err(pages.bad("RNTuple page range is missing its element offset"));
                }
            }
        }
        Ok(())
    };
    validate().map_err(|error| extent.attribute(error))
}
