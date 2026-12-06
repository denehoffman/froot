mod query;

use super::{
    DatasetOrigin, RNTuple, RNTupleBatchReader, RNTupleEnvelopeExtent, RNTupleFieldRole,
    layout::{Anchor, Header},
    open_dataset,
    wire::{Text, Wire},
};
use crate::{
    BudgetBuffer, Error, ErrorKind, EventBatch, EventMapping, FieldHandle, Fields, PreparedMapping,
    PrimitiveSlice, PrimitiveType, RecordColumns, RootFile, Shape, io::ByteSource,
    resources::BudgetArray, value::RecordStorage,
};
pub use query::{
    RNTupleAttributeMatch, RNTupleAttributeQuery, RNTupleAttributeRelation, RNTupleEntryRange,
};
use std::ops::Range;

/// The name and wrapper schema version of a set linked from an RNTuple.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RNTupleAttributeSetDescriptor<'a> {
    pub name: &'a str,
    pub schema_major: u16,
    pub schema_minor: u16,
}

#[derive(Clone, Copy, Default)]
struct Link {
    name: Text,
    schema_major: u16,
    schema_minor: u16,
    anchor: RNTupleEnvelopeExtent,
}

pub(super) struct AttributeLinks {
    bytes: BudgetBuffer,
    links: BudgetArray<Link>,
}

impl AttributeLinks {
    pub(super) fn parse<S: ByteSource>(
        file: &RootFile<S>,
        anchor: &Anchor,
        wire: &mut Wire<'_>,
        allowed: bool,
    ) -> Result<Option<Self>, Error> {
        let (list, count) = wire.list(32)?;
        if count == 0 {
            return Ok(None);
        }
        if !allowed {
            return Err(list.unsupported("nested RNTuple attribute sets are unsupported"));
        }
        let budget = file.memory_budget();
        let (mut list, contents) = list.localize();
        let mut links = BudgetArray::filled(&budget, count, Link::default(), list.offset())?;
        for item in links.as_mut_slice() {
            file.check_cancelled("parsing RNTuple attribute links", list.offset())?;
            let mut record = list.record()?;
            item.schema_major = record.u16()?;
            item.schema_minor = record.u16()?;
            let decoded_bytes = u64::from(record.u32()?);
            let stored_bytes = record.u32()? as i32;
            if stored_bytes < 0 {
                return Err(
                    record.unsupported("extended RNTuple attribute anchor locator is unsupported")
                );
            }
            item.anchor = RNTupleEnvelopeExtent {
                offset: record.u64()?,
                stored_bytes: stored_bytes as u64,
                decoded_bytes,
            };
            anchor.validate_extent(file, item.anchor)?;
            if anchor.overlaps_metadata(&(item.anchor.offset..item.anchor.end())) {
                return Err(record.bad("RNTuple attribute anchor overlaps owner metadata"));
            }
            item.name = record.name()?;
            if item.name.get(contents).starts_with("__") {
                return Err(record.bad("reserved RNTuple attribute set name"));
            }
        }
        let mut names = BudgetArray::filled(&budget, count, b"".as_slice(), list.offset())?;
        for (name, link) in names.as_mut_slice().iter_mut().zip(links.as_slice()) {
            *name = link.name.bytes(contents);
        }
        names.as_mut_slice().sort_unstable();
        if names.as_slice().windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(list.bad("duplicate RNTuple attribute set name"));
        }
        drop(names);
        let mut bytes = budget.allocate_at(
            contents.len(),
            "RNTuple attribute link metadata",
            list.offset(),
        )?;
        bytes.as_mut_slice().copy_from_slice(contents);
        Ok(Some(Self { bytes, links }))
    }

    pub(super) fn len(&self) -> usize {
        self.links.as_slice().len()
    }

    pub(super) fn anchors(&self) -> impl Iterator<Item = RNTupleEnvelopeExtent> + '_ {
        self.links.as_slice().iter().map(|link| link.anchor)
    }

    fn descriptor(&self, link: Link) -> RNTupleAttributeSetDescriptor<'_> {
        RNTupleAttributeSetDescriptor {
            name: link.name.get(self.bytes.as_slice()),
            schema_major: link.schema_major,
            schema_minor: link.schema_minor,
        }
    }
}

impl<'a, S: ByteSource> RNTuple<'a, S> {
    /// List linked sets in stored order without opening their datasets.
    pub fn attribute_sets(
        &self,
    ) -> impl ExactSizeIterator<Item = RNTupleAttributeSetDescriptor<'_>> {
        self.attributes
            .as_ref()
            .map_or([].as_slice(), |links| links.links.as_slice())
            .iter()
            .copied()
            .map(move |link| {
                self.attributes
                    .as_ref()
                    .expect("attribute links")
                    .descriptor(link)
            })
    }

    /// Open a linked set by its literal name, using the same file owner and budget.
    pub fn open_attribute_set(
        &self,
        name: &str,
    ) -> Result<Option<RNTupleAttributeSet<'a, S>>, Error> {
        let Some(links) = &self.attributes else {
            return Ok(None);
        };
        let Some(link) = links
            .links
            .as_slice()
            .iter()
            .copied()
            .find(|link| link.name.get(links.bytes.as_slice()) == name)
        else {
            return Ok(None);
        };
        if (link.schema_major, link.schema_minor) != (1, 0) {
            return Err(link.anchor.error(
                ErrorKind::Unsupported,
                "unsupported RNTuple attribute schema version",
            ));
        }
        let file = self.file;
        let payload = link.anchor.read(file)?;
        let offset = link.anchor.offset;
        let anchor = Anchor::parse(file, payload.as_slice(), offset, offset..link.anchor.end())
            .map_err(|error| link.anchor.attribute(error))?;
        drop(payload);
        for extent in [anchor.header, anchor.footer] {
            if self
                .anchor
                .overlaps_metadata(&(extent.offset..extent.end()))
                || self
                    .metadata_extents
                    .as_slice()
                    .iter()
                    .any(|other| extent.overlaps(*other))
            {
                return Err(extent.error(
                    ErrorKind::Malformed,
                    "linked RNTuple envelope overlaps owner metadata",
                ));
            }
        }
        let data = open_dataset(
            file,
            anchor,
            DatasetOrigin {
                directory_offset: self.directory_offset,
                key_offset: offset,
                key_cycle: 0,
                name: name.as_bytes(),
                allow_attributes: false,
            },
            None,
        )?;
        RNTupleAttributeSet::new(data, self).map(Some)
    }
}

fn invalid_wrapper(extent: RNTupleEnvelopeExtent) -> Error {
    extent.error(
        ErrorKind::Malformed,
        "invalid RNTuple 1.0 attribute wrapper",
    )
}

pub(super) fn validate_schema(header: &Header, anchor: &Anchor) -> Result<usize, Error> {
    if !header.aliases.as_slice().is_empty()
        || header
            .fields
            .as_slice()
            .iter()
            .any(|field| field.projection.is_some())
    {
        return Err(anchor.header.error(
            ErrorKind::Unsupported,
            "RNTuple attribute sets cannot use stored projections or aliases",
        ));
    }
    if header
        .fields
        .as_slice()
        .iter()
        .any(|field| field.role == RNTupleFieldRole::Streamer)
    {
        return Err(anchor.header.error(
            ErrorKind::Unsupported,
            "RNTuple attribute sets cannot use ROOT-streamed fields",
        ));
    }
    let malformed = || invalid_wrapper(anchor.header);
    let bytes = header.bytes.as_slice();
    let mut fields = header
        .fields
        .as_slice()
        .iter()
        .filter(|field| field.parent.is_none());
    for name in [b"_rangeStart".as_slice(), b"_rangeLen"] {
        let field = fields.next().ok_or_else(malformed)?;
        if field.name.bytes(bytes) != name
            || field.type_name.bytes(bytes) != b"std::uint64_t"
            || !field.is_plain_v0()
            || field.repetitions.is_some()
        {
            return Err(malformed());
        }
    }
    let user = fields.next().ok_or_else(malformed)?;
    if user.name.bytes(bytes) != b"_userData"
        || !user.type_name.bytes(bytes).is_empty()
        || !user.is_composite_v0(RNTupleFieldRole::Record)
        || fields.next().is_some()
    {
        return Err(malformed());
    }
    Ok(user.id.index() as usize)
}

/// A linked set with its native user fields and original attribute-row coordinates.
pub struct RNTupleAttributeSet<'a, S> {
    data: RNTuple<'a, S>,
    user: FieldHandle,
    start: FieldHandle,
    length: FieldHandle,
    owner_offset: u64,
    owner_entries: u64,
}

impl<'a, S: ByteSource> RNTupleAttributeSet<'a, S> {
    fn new(data: RNTuple<'a, S>, owner: &RNTuple<'a, S>) -> Result<Self, Error> {
        let malformed = || invalid_wrapper(data.anchor.header);
        let mut fields = data.schema().fields();
        let start = fields.next().ok_or_else(malformed)?;
        let length = fields.next().ok_or_else(malformed)?;
        let user = fields.next().ok_or_else(malformed)?;
        if start.shape() != Some(Shape::Primitive(PrimitiveType::U64))
            || length.shape() != Some(Shape::Primitive(PrimitiveType::U64))
        {
            return Err(malformed());
        }
        if user.shape() != Some(Shape::Record) {
            return Err(data.anchor.header.error(
                ErrorKind::Unsupported,
                "RNTuple attribute set contains unadmitted native user fields",
            ));
        }
        Ok(Self {
            data,
            user,
            start,
            length,
            owner_offset: owner.key_offset,
            owner_entries: owner.entries(),
        })
    }

    pub fn name(&self) -> &str {
        std::str::from_utf8(self.data.key_name()).expect("validated set name")
    }

    pub fn entries(&self) -> u64 {
        self.data.entries()
    }

    /// The user schema's immediate fields, in declaration order.
    pub fn fields(&self) -> Fields {
        self.user.children().expect("bound user record")
    }

    pub fn prepare_mapping<M: EventMapping>(&self) -> Result<PreparedMapping<M>, Error> {
        self.data.prepare(&self.user)?.prepare_mapping()
    }

    /// Read original attribute rows, including rows with empty owner ranges.
    pub fn reader(
        &self,
        rows: Range<u64>,
        event_cap: usize,
        byte_target: usize,
    ) -> Result<RNTupleAttributeReader<'_, 'a, S>, Error> {
        let mut reader = self
            .data
            .prepare(&self.user)?
            .reader(rows, event_cap, byte_target)?;
        reader.attribute_read = Some(self.attribute_read(true));
        Ok(RNTupleAttributeReader {
            reader,
            start: &self.start,
            length: &self.length,
        })
    }

    fn attribute_read(&self, include_values: bool) -> AttributeRead {
        AttributeRead {
            start: self.start.index,
            length: self.length.index,
            owner_entries: self.owner_entries,
            include_values,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct AttributeRead {
    pub(super) start: usize,
    pub(super) length: usize,
    owner_entries: u64,
    pub(super) include_values: bool,
}

impl AttributeRead {
    pub(super) fn validate(
        self,
        storage: &RecordStorage,
        extent: RNTupleEnvelopeExtent,
    ) -> Result<(), Error> {
        let (PrimitiveSlice::U64(starts), PrimitiveSlice::U64(lengths)) = (
            storage.primitive_column(self.start),
            storage.primitive_column(self.length),
        ) else {
            unreachable!("bound unsigned attribute ranges")
        };
        if starts.iter().zip(lengths).any(|(&start, &length)| {
            start
                .checked_add(length)
                .is_none_or(|end| end > self.owner_entries)
        }) {
            return Err(extent.error(
                ErrorKind::Malformed,
                "RNTuple attribute range exceeds its owner entries",
            ));
        }
        Ok(())
    }
}

/// Ordered reading of attribute rows from a linked set.
pub struct RNTupleAttributeReader<'r, 'a, S> {
    reader: RNTupleBatchReader<'r, 'a, S>,
    start: &'r FieldHandle,
    length: &'r FieldHandle,
}

impl<S: ByteSource> RNTupleAttributeReader<'_, '_, S> {
    /// The next original attribute-row ID.
    pub fn next_entry(&self) -> u64 {
        self.reader.next_entry()
    }

    pub fn try_next_batch(&mut self) -> Result<Option<RNTupleAttributeBatch>, Error> {
        self.reader.try_next_batch().map(|batch| {
            batch.map(|data| RNTupleAttributeBatch {
                data,
                start: self.start.clone(),
                length: self.length.clone(),
            })
        })
    }

    pub fn batches(&mut self) -> impl Iterator<Item = Result<RNTupleAttributeBatch, Error>> + '_ {
        let (start, length) = (self.start, self.length);
        self.reader.batches().map(move |batch| {
            batch.map(|data| RNTupleAttributeBatch {
                data,
                start: start.clone(),
                length: length.clone(),
            })
        })
    }
}

/// Retained native user values and validated owner ranges for a group of attribute rows.
#[derive(Clone)]
pub struct RNTupleAttributeBatch {
    data: EventBatch,
    start: FieldHandle,
    length: FieldHandle,
}

impl RNTupleAttributeBatch {
    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Original attribute-row IDs, distinct from the associated owner ranges.
    pub fn entry_range(&self) -> Range<u64> {
        self.data.entry_range()
    }

    /// The original half-open range in the owner for a row within this batch.
    pub fn range(&self, row: usize) -> Result<Range<u64>, Error> {
        self.data.entry_at(row)?;
        let (starts, lengths) = range_columns(&self.data, &self.start, &self.length)?;
        Ok(starts[row]..starts[row] + lengths[row])
    }

    pub fn records(&self) -> RecordColumns<'_> {
        self.data
            .column(self.data.field())
            .and_then(|column| column.as_record())
            .expect("validated user records")
    }

    /// Access the selected user record through the shared batch and mapping API.
    pub fn values(&self) -> &EventBatch {
        &self.data
    }
}

fn range_columns<'b>(
    data: &'b EventBatch,
    start: &FieldHandle,
    length: &FieldHandle,
) -> Result<(&'b [u64], &'b [u64]), Error> {
    let root = data.record_columns()?;
    Ok((
        root.column(start)?.as_u64()?,
        root.column(length)?.as_u64()?,
    ))
}
