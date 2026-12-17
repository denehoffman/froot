use super::{
    CHAR_COLUMN, RNTuple, RNTupleEnvelopeExtent, RNTuplePhysicalColumn, SWITCH_COLUMN,
    attributes::AttributeRead,
    index::IndexEncoding,
    pages::{Cluster, ColumnPages, Page, PageBuffer, PageList, PageRanges},
    projection::MemberProjection,
    read_schema::{FixedSelection, Selection},
};
use crate::{
    Error, ErrorKind, EventBatch, FieldHandle, PrimitiveType, ScalarValue, Schema,
    io::ByteSource,
    primitive::PrimitiveColumn,
    resources::BudgetArray,
    value::{
        RecordStorage,
        choice::{CaseSlot, ChoiceStorage},
    },
};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
};

#[derive(Clone, Copy)]
pub(super) struct ColumnTail {
    cluster: u64,
    cluster_end: u64,
    start: u64,
    end: u64,
    page: Option<Page>,
}

pub(super) type ColumnTails = BudgetArray<Option<ColumnTail>>;

pub(super) fn decode<S: ByteSource>(
    ntuple: &RNTuple<'_, S>,
    field: &FieldHandle,
    entries: Range<u64>,
    byte_target: usize,
    previous: Option<&ColumnTails>,
    attributes: Option<AttributeRead>,
    members: Option<&MemberProjection>,
) -> Result<(EventBatch, ColumnTails), Error> {
    let file = ntuple.file;
    let budget = file.memory_budget();
    let before = budget.snapshot().retained_bytes;
    let output = members.map_or(field, |members| &members.layout.field);
    let attempt = |reuse: bool| {
        let mut pages = RefCell::new(PageReads {
            ranges: PageRanges::default(),
            packed: reuse.then(PageBuffer::default),
        });
        let result = (|| -> Result<_, Error> {
            if let Some(previous) = previous {
                for page in previous
                    .as_slice()
                    .iter()
                    .flatten()
                    .filter_map(|tail| tail.page)
                {
                    pages.get_mut().ranges.observe(page, &budget)?;
                }
            }
            let charge = EventBatch::reserve_control(&budget)?;
            let Segment {
                mut end,
                mut storage,
                mut tails,
            } = read_segment(
                ntuple,
                output,
                entries.clone(),
                previous,
                attributes,
                members,
                &pages,
            )?;
            if members.is_some() && end < entries.end {
                let max_parts = (entries.end - entries.start) as usize;
                let mut parts = BudgetArray::empty_slots(&budget, max_parts.min(4))?;
                parts.as_mut_slice()[0] = Some(storage);
                let mut count = 1;
                while end < entries.end {
                    let next = read_segment(
                        ntuple,
                        output,
                        end..entries.end,
                        Some(&tails),
                        attributes,
                        members,
                        &pages,
                    )?;
                    end = next.end;
                    tails = next.tails;
                    if count == parts.as_slice().len() {
                        let mut expanded = BudgetArray::empty_slots(
                            &budget,
                            count.saturating_mul(2).min(max_parts),
                        )?;
                        for (new, old) in
                            expanded.as_mut_slice().iter_mut().zip(parts.as_mut_slice())
                        {
                            *new = old.take();
                        }
                        parts = expanded;
                    }
                    parts.as_mut_slice()[count] = Some(next.storage);
                    count += 1;
                }
                pages.get_mut().packed = None;
                let mut refs = BudgetArray::filled(&budget, count, None, ntuple.key_offset)?;
                for (reference, part) in refs.as_mut_slice().iter_mut().zip(parts.as_slice()) {
                    *reference = part.as_ref();
                }
                storage = RecordStorage::concatenate(output.schema(), refs.as_slice())?;
            }
            pages.get_mut().ranges.validate()?;
            Ok((
                Segment {
                    end,
                    storage,
                    tails,
                },
                charge,
            ))
        })();
        (
            result,
            pages
                .into_inner()
                .packed
                .is_some_and(|page| page.is_loaded()),
        )
    };
    // An optional retained page may have competed with a later required
    // allocation. Retry the same batch with streamed, temporary page buffers.
    let (first, retained_page) = attempt(true);
    let (
        Segment {
            end,
            storage,
            tails,
        },
        charge,
    ) = match first {
        Err(error) if retained_page && error.kind == ErrorKind::ResourceLimit => attempt(false).0,
        result => result,
    }?;
    let rows = (end - entries.start) as usize;
    if rows > 1 && budget.snapshot().retained_bytes - before > byte_target as u64 {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "RNTuple structural batch extent exceeds its target",
            ntuple.key_offset,
            0,
        ));
    }
    file.check_cancelled("publishing native RNTuple composite", ntuple.key_offset)?;
    Ok((
        EventBatch::structural(
            output.clone(),
            field.clone(),
            None,
            entries.start,
            rows,
            storage,
            charge,
        ),
        tails,
    ))
}

struct PageReads {
    ranges: PageRanges,
    packed: Option<PageBuffer>,
}

struct Segment {
    end: u64,
    storage: RecordStorage,
    tails: ColumnTails,
}

fn read_segment<S: ByteSource>(
    ntuple: &RNTuple<'_, S>,
    output: &FieldHandle,
    entries: Range<u64>,
    previous: Option<&ColumnTails>,
    attributes: Option<AttributeRead>,
    members: Option<&MemberProjection>,
    pages: &RefCell<PageReads>,
) -> Result<Segment, Error> {
    let group = ntuple.groups_for(entries.clone()).next().ok_or_else(|| {
        Error::new(
            ErrorKind::Malformed,
            "missing RNTuple cluster",
            ntuple.key_offset,
            0,
        )
    })?;
    let extent = group.page_list;
    let file = ntuple.file;
    let wire = extent.read(file)?;
    let mut list =
        PageList::open(wire.as_slice(), group, &ntuple.header).map_err(|e| extent.attribute(e))?;
    while let Some(cluster) = list.next_cluster().map_err(|e| extent.attribute(e))? {
        if entries.start >= cluster.entries.end {
            continue;
        }
        let end = entries.end.min(cluster.entries.end);
        let rows = (end - entries.start) as usize;
        let budget = file.memory_budget();
        let schema = output.schema();
        let mut storage = match attributes {
            Some(read) if !read.include_values => RecordStorage::new_columns(
                &budget,
                ntuple.schema(),
                &[read.start, read.length],
                rows,
            )?,
            Some(_) => RecordStorage::new(&budget, ntuple.schema(), rows)?,
            None => RecordStorage::new_field(&budget, schema, output.index, rows)?,
        };
        let mut tails = BudgetArray::filled(
            &budget,
            members.map_or_else(
                || ntuple.physical_columns().len(),
                MemberProjection::lane_count,
            ),
            None,
            extent.offset,
        )?;
        if let Some(previous) = previous {
            tails.as_mut_slice().copy_from_slice(previous.as_slice());
        }
        let first = cluster.entries.start;
        let domain = Domain {
            selected: entries.start - first..end - first,
            count: cluster.entries.end - first,
            base: Cell::new(Some(first)),
        };
        let mut input = ReadCluster {
            ntuple,
            cluster,
            extent,
            tails: &mut tails,
            schema,
            members,
            pages,
        };
        if let Some(read) = attributes {
            input.read_field(read.start, &domain, &mut storage)?;
            input.read_field(read.length, &domain, &mut storage)?;
            read.validate(&storage, extent)?;
        }
        if attributes.is_none_or(|read| read.include_values) {
            input.read_field(output.index, &domain, &mut storage)?;
        }
        crate::value::validate(&mut storage)?;
        return Ok(Segment {
            end,
            storage,
            tails,
        });
    }
    Err(extent.error(
        ErrorKind::Malformed,
        "RNTuple page list has no requested cluster",
    ))
}

struct Domain {
    selected: Range<u64>,
    count: u64,
    base: Cell<Option<u64>>,
}

struct ReadCluster<'a, 'r, 'w, S> {
    ntuple: &'r RNTuple<'a, S>,
    cluster: Cluster<'w>,
    extent: RNTupleEnvelopeExtent,
    tails: &'r mut ColumnTails,
    schema: &'r Schema,
    members: Option<&'r MemberProjection>,
    pages: &'r RefCell<PageReads>,
}

impl<S: ByteSource> ReadCluster<'_, '_, '_, S> {
    fn selection(&self, field: usize) -> Selection {
        let source = self
            .members
            .map_or(field, |members| members.layout.sources.as_slice()[field]);
        self.ntuple.read_schema.fields.as_slice()[source]
            .selection
            .expect("bound RNTuple composite child")
    }

    fn bad(&self, context: &'static str) -> Error {
        self.extent.error(ErrorKind::Malformed, context)
    }

    fn read_field(
        &mut self,
        field: usize,
        domain: &Domain,
        storage: &mut RecordStorage,
    ) -> Result<(), Error> {
        let schema = self.schema;
        let selection = self.selection(field);
        self.ntuple
            .file
            .check_cancelled("reading RNTuple composite field", self.extent.offset)?;
        match selection {
            Selection::Record(_) => {
                storage.mark_column(field);
                for child in schema.fields_for(schema.child(field).unwrap()) {
                    self.read_field(child.index, domain, storage)?;
                }
            }
            Selection::Fixed(fixed) => {
                let (column, selected) = self.fixed_plan(fixed, domain)?;
                let (start, output) = storage.primitive_output(field);
                self.unpack(fixed, &column, selected, output, start)?;
            }
            Selection::Cardinality(physical, kind) => {
                let index = self.offsets(physical, domain)?;
                let (start, output) = storage.primitive_output(field);
                for (row, offsets) in index.offsets.as_slice().windows(2).enumerate() {
                    let len = offsets[1] - offsets[0];
                    let value = match kind {
                        PrimitiveType::U64 => ScalarValue::U64(len as u64),
                        PrimitiveType::U32 => {
                            ScalarValue::U32(u32::try_from(len).map_err(|_| {
                                self.bad("RNTuple cardinality exceeds its declared width")
                            })?)
                        }
                        _ => unreachable!("bound cardinality type"),
                    };
                    output.set(start + row, value);
                }
            }
            Selection::Optional(index) => {
                let child = schema
                    .fields_for(schema.child(field).unwrap())
                    .next()
                    .unwrap();
                let indexes = self.offsets(index, domain)?;
                if indexes.child.count > domain.count {
                    return Err(
                        self.bad("RNTuple optional child count exceeds its parent elements")
                    );
                }
                let count = indexes.offsets.as_slice().len() - 1;
                let budget = self.ntuple.file.memory_budget();
                let mut slots =
                    BudgetArray::filled(&budget, count, CaseSlot::default(), self.extent.offset)?;
                for (slot, span) in slots
                    .as_mut_slice()
                    .iter_mut()
                    .zip(indexes.offsets.as_slice().windows(2))
                {
                    match span[1] - span[0] {
                        0 => (),
                        1 => *slot = CaseSlot::present(1, span[0]),
                        _ => {
                            return Err(self.bad("RNTuple optional contains more than one element"));
                        }
                    }
                }
                let mut cases = BudgetArray::empty_slots(&budget, 1)?;
                cases.as_mut_slice()[0] = self.read_case(child.index, &indexes.child)?;
                storage.replace_choice(field, ChoiceStorage { slots, cases });
            }
            Selection::Variant(switch) => {
                let children = schema.fields_for(schema.child(field).unwrap());
                let choice = self.variant(switch, domain, children)?;
                storage.replace_choice(field, choice);
            }
            Selection::PrimitiveSequence { index, child } => {
                let index = self.offsets(index, domain)?;
                let (column, selected) = self.fixed_plan(child, &index.child)?;
                let len = usize::try_from(selected.end - selected.start).map_err(|_| {
                    self.extent.error(
                        ErrorKind::ResourceLimit,
                        "RNTuple sequence exceeds addressable memory",
                    )
                })?;
                let mut values = PrimitiveColumn::new(
                    &self.ntuple.file.memory_budget(),
                    child.native.primitive,
                    len,
                )?;
                self.unpack(child, &column, selected, &mut values, 0)?;
                storage.replace_primitive_sequence(field, index.offsets, values, child.elements);
            }
            Selection::Streamed(..) => {
                return Err(self.extent.error(
                    ErrorKind::Unsupported,
                    "nested ROOT-streamed RNTuple fields are unsupported",
                ));
            }
            Selection::Bytes(columns) => {
                let index = self.offsets(columns.index, domain)?;
                let data = self.column(columns.bytes, index.child.count, &index.child, 1)?;
                if data.column.type_code != CHAR_COLUMN {
                    return Err(self.extent.error(
                        ErrorKind::Unsupported,
                        "RNTuple active string byte representation is unsupported",
                    ));
                }
                let base = data.elements.start;
                let selected = base + index.child.selected.start..base + index.child.selected.end;
                let size = *index.offsets.as_slice().last().unwrap();
                let mut out = self.ntuple.file.memory_budget().allocate_at(
                    size,
                    "RNTuple nested byte values",
                    self.extent.offset,
                )?;
                self.visit(&data, selected.clone(), |page, bytes, span| {
                    let from = (span.start - page.first) as usize..(span.end - page.first) as usize;
                    let to = (span.start - selected.start) as usize
                        ..(span.end - selected.start) as usize;
                    out.as_mut_slice()[to].copy_from_slice(&bytes[from]);
                    Ok(())
                })?;
                storage.replace_bytes(field, index.offsets, out);
            }
            Selection::Sequence(column) => {
                let index = self.offsets(column, domain)?;
                let node = schema.child(field).unwrap();
                let size = *index.offsets.as_slice().last().unwrap();
                let mut elements =
                    RecordStorage::new_node(&self.ntuple.file.memory_budget(), schema, node, size)?;
                for child in schema.fields_for(node) {
                    self.read_field(child.index, &index.child, &mut elements)?;
                }
                storage.replace_sequence(field, index.offsets, elements);
            }
        }
        Ok(())
    }

    fn read_case(&mut self, field: usize, domain: &Domain) -> Result<Option<RecordStorage>, Error> {
        if domain.selected.is_empty() {
            self.check_element_extent(field, domain)?;
            return Ok(None);
        }
        let len = usize::try_from(domain.selected.end - domain.selected.start).map_err(|_| {
            self.extent.error(
                ErrorKind::ResourceLimit,
                "RNTuple choice exceeds addressable memory",
            )
        })?;
        let mut storage =
            RecordStorage::new_field(&self.ntuple.file.memory_budget(), self.schema, field, len)?;
        self.read_field(field, domain, &mut storage)?;
        Ok(Some(storage))
    }

    fn variant(
        &mut self,
        switch: RNTuplePhysicalColumn,
        domain: &Domain,
        children: crate::Fields,
    ) -> Result<ChoiceStorage, Error> {
        let switches = self.column(switch, domain.count, domain, 1)?;
        if switches.column.type_code != SWITCH_COLUMN {
            return Err(self.extent.error(
                ErrorKind::Unsupported,
                "RNTuple active switch representation is unsupported",
            ));
        }
        let budget = self.ntuple.file.memory_budget();
        let mut ranges = BudgetArray::filled(
            &budget,
            children.len(),
            CaseRange::default(),
            self.extent.offset,
        )?;
        let rows = (domain.selected.end - domain.selected.start) as usize;
        let mut slots =
            BudgetArray::filled(&budget, rows, CaseSlot::default(), self.extent.offset)?;
        let base = switches.elements.start;
        // Each case has its own cluster-local coordinates. Establish the full
        // child counts and the selected intervals from the same switch scan.
        self.visit(&switches, switches.elements.clone(), |page, bytes, span| {
            if page.is_zero() {
                return Ok(());
            }
            for element in span {
                let offset = (element - page.first) as usize * 12;
                let index = u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap());
                let tag = u32::from_le_bytes(bytes[offset + 8..offset + 12].try_into().unwrap());
                if tag == 0 {
                    continue;
                }
                let case = ranges
                    .as_mut_slice()
                    .get_mut((tag - 1) as usize)
                    .ok_or_else(|| self.bad("RNTuple variant tag exceeds declared alternatives"))?;
                if index != case.count {
                    return Err(self.bad("RNTuple variant index differs from its case coordinate"));
                }
                case.count += 1;
                let row = element - base;
                if row < domain.selected.start {
                    case.start = case.count;
                    case.end = case.count;
                } else if row < domain.selected.end {
                    case.end = case.count;
                    slots.as_mut_slice()[(row - domain.selected.start) as usize] =
                        CaseSlot::present(tag as u8, (index - case.start) as usize);
                }
            }
            Ok(())
        })?;
        let mut cases = BudgetArray::empty_slots(&budget, children.len())?;
        for ((field, range), case) in children.zip(ranges.as_slice()).zip(cases.as_mut_slice()) {
            *case = self.read_case(
                field.index,
                &Domain {
                    count: range.count,
                    selected: range.start..range.end,
                    base: Cell::new(None),
                },
            )?;
        }
        Ok(ChoiceStorage { slots, cases })
    }

    fn check_element_extent(&self, mut field: usize, domain: &Domain) -> Result<(), Error> {
        loop {
            let selection = self.selection(field);
            if matches!(selection, Selection::Record(_)) {
                let schema = self.schema;
                field = schema.record_start(schema.child(field).unwrap());
                continue;
            }
            let scale = match selection {
                Selection::Fixed(fixed) => fixed.elements as u64,
                _ => 1,
            };
            let count = domain
                .count
                .checked_mul(scale)
                .ok_or_else(|| self.bad("RNTuple child array extent overflow"))?;
            return self
                .cluster
                .pages(
                    &self.ntuple.page_source(),
                    selection
                        .primary()
                        .expect("native choice cases have a physical dependency"),
                    count,
                    self.scaled_start(domain, scale)?,
                )
                .map(|_| ())
                .map_err(|e| self.extent.attribute(e));
        }
    }

    fn fixed_plan(
        &mut self,
        fixed: FixedSelection,
        domain: &Domain,
    ) -> Result<(ColumnPages, Range<u64>), Error> {
        let scale = fixed.elements as u64;
        let count = domain
            .count
            .checked_mul(scale)
            .ok_or_else(|| self.bad("RNTuple child array extent overflow"))?;
        let column = self.column(fixed.column, count, domain, scale)?;
        let base = column.elements.start;
        Ok((
            column,
            base + domain.selected.start * scale..base + domain.selected.end * scale,
        ))
    }

    fn unpack(
        &self,
        fixed: FixedSelection,
        column: &ColumnPages,
        selected: Range<u64>,
        output: &mut PrimitiveColumn,
        start: usize,
    ) -> Result<(), Error> {
        let native = fixed.encoding(column.column.type_code).ok_or_else(|| {
            self.extent.error(
                ErrorKind::Unsupported,
                "RNTuple active scalar representation is unsupported",
            )
        })?;
        self.visit(column, selected.clone(), |page, bytes, span| {
            if page.is_zero() {
                return Ok(());
            }
            native.unpack(
                bytes,
                (span.start - page.first) as usize..(span.end - page.first) as usize,
                output,
                start + (span.start - selected.start) as usize,
            );
            Ok(())
        })
    }

    fn scaled_start(&self, domain: &Domain, scale: u64) -> Result<Option<u64>, Error> {
        domain
            .base
            .get()
            .map(|base| {
                base.checked_mul(scale)
                    .ok_or_else(|| self.bad("RNTuple composite column coordinate overflow"))
            })
            .transpose()
    }

    fn column(
        &mut self,
        physical: RNTuplePhysicalColumn,
        count: u64,
        domain: &Domain,
        scale: u64,
    ) -> Result<ColumnPages, Error> {
        let column = self
            .cluster
            .pages(
                &self.ntuple.page_source(),
                physical,
                count,
                self.scaled_start(domain, scale)?,
            )
            .map_err(|e| self.extent.attribute(e))?;
        let base = column.elements.start;
        let cluster = self.cluster.entries.start;
        let lane = self
            .members
            .map_or(physical.id.index() as usize, |members| {
                members.lane_slot(physical.id)
            });
        let previous = self.tails.as_slice()[lane];
        let expected = previous.and_then(|tail| {
            if tail.cluster == cluster {
                Some(tail.start)
            } else if tail.cluster_end == cluster {
                Some(tail.end)
            } else {
                None
            }
        });
        if base % scale != 0
            || expected.is_some_and(|expected| expected != base)
            || domain.base.get().is_some_and(|start| start != base / scale)
            || cluster == 0 && base != 0
        {
            return Err(self.bad("RNTuple composite columns disagree on their cluster coordinates"));
        }
        domain.base.set(Some(base / scale));
        let pages = column.pages.as_slice();
        let budget = self.ntuple.file.memory_budget();
        let ranges = &mut self.pages.borrow_mut().ranges;
        for &page in pages {
            ranges.observe(page, &budget)?;
        }
        self.tails.as_mut_slice()[lane] = Some(ColumnTail {
            cluster,
            cluster_end: self.cluster.entries.end,
            start: base,
            end: column.elements.end,
            page: pages
                .last()
                .copied()
                .or(previous.and_then(|tail| tail.page)),
        });
        Ok(column)
    }

    fn offsets(
        &mut self,
        physical: RNTuplePhysicalColumn,
        domain: &Domain,
    ) -> Result<Indexes, Error> {
        let column = self.column(physical, domain.count, domain, 1)?;
        let file = self.ntuple.file;
        let physical = column.column;
        let encoding = IndexEncoding::from_code(physical.type_code).ok_or_else(|| {
            self.extent.error(
                ErrorKind::Unsupported,
                "RNTuple active index representation is unsupported",
            )
        })?;
        let total = if let Some(&page) = column.pages.as_slice().last() {
            self.with_page(page, |bytes| encoding.page(page, bytes).terminal())?
        } else {
            0
        };
        let rows = (domain.selected.end - domain.selected.start) as usize;
        let mut offsets =
            BudgetArray::filled(&file.memory_budget(), rows + 1, 0usize, self.extent.offset)?;
        let base = column.elements.start;
        let mut lower = (domain.selected.start == 0).then_some(0);
        let mut last = 0;
        let mut at = 0;
        if rows != 0 {
            let selected =
                base + domain.selected.start.saturating_sub(1)..base + domain.selected.end;
            self.visit(&column, selected, |page, bytes, span| {
                encoding.page(page, bytes).visit(span, |value| {
                    if value < last || value > total {
                        return Err(self.bad(
                            "RNTuple collection offsets are decreasing or exceed child count",
                        ));
                    }
                    if let Some(start) = lower {
                        at += 1;
                        offsets.as_mut_slice()[at] =
                            usize::try_from(value - start).map_err(|_| {
                                self.extent.error(
                                    ErrorKind::ResourceLimit,
                                    "RNTuple collection exceeds addressable memory",
                                )
                            })?;
                    } else {
                        lower = Some(value);
                    }
                    last = value;
                    Ok(())
                })
            })?;
        }
        if at != rows {
            return Err(self.bad("RNTuple index pages do not cover their parent elements"));
        }
        Ok(Indexes {
            offsets,
            child: Domain {
                selected: lower.unwrap_or(0)..last,
                count: total,
                base: Cell::new(None),
            },
        })
    }

    fn visit(
        &self,
        column: &ColumnPages,
        selected: Range<u64>,
        mut visit: impl FnMut(Page, &[u8], Range<u64>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if selected.is_empty() {
            return Ok(());
        }
        let pages = column.pages.as_slice();
        let first = pages.partition_point(|page| page.end <= selected.start);
        for &page in &pages[first..] {
            let start = page.first.max(selected.start);
            let end = page.end.min(selected.end);
            if start >= end {
                break;
            }
            self.with_page(page, |bytes| visit(page, bytes, start..end))?;
        }
        Ok(())
    }

    fn with_page<T>(
        &self,
        page: Page,
        use_bytes: impl FnOnce(&[u8]) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let file = self.ntuple.file;
        let mut pages = self.pages.borrow_mut();
        if let Some(packed) = &mut pages.packed {
            use_bytes(packed.read(file, page)?)
        } else {
            use_bytes(page.read(file)?.as_slice())
        }
    }
}

struct Indexes {
    offsets: BudgetArray<usize>,
    child: Domain,
}

#[derive(Clone, Copy, Default)]
struct CaseRange {
    count: u64,
    start: u64,
    end: u64,
}
