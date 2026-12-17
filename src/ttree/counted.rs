use super::{BasketEntries, BatchReader, Error, ErrorKind, EventBatch, PrimitiveType, ReadWindow};
use super::{fixed, split};
use crate::io::ByteSource;
use crate::primitive::PrimitiveColumn;
use crate::resources::BudgetArray;
use std::ops::Range;

#[derive(Clone, Copy)]
pub(super) struct CounterLeaf {
    pub position: usize,
    pub name: split::Span,
    pub maximum: u32,
}

#[derive(Clone, Copy)]
pub(super) struct CountedLeaf {
    dimensions: split::Span,
    counter_name: split::Span,
    counter_position: usize,
    pub counter_index: Option<usize>,
    pub kind: PrimitiveType,
    elements: usize,
    encoding: crate::leaf::Encoding,
}

impl CountedLeaf {
    pub fn parse(
        name: &[u8],
        title: &[u8],
        raw: &[u8],
        kind: PrimitiveType,
        declared: usize,
        counter_position: usize,
        encoding: crate::leaf::Encoding,
    ) -> Option<Self> {
        let suffix = title.strip_prefix(name)?.strip_prefix(b"[")?;
        let close = suffix.iter().position(|&byte| byte == b']')?;
        let counter = &suffix[..close];
        if counter.is_empty() {
            return None;
        }
        let dimensions = &suffix[close + 1..];
        let elements = fixed::checked_extent(dimensions)?;
        (elements == declared && elements.checked_mul(kind.width())? <= i32::MAX as usize)
            .then_some(Self {
                dimensions: split::Span::of(dimensions, raw),
                counter_name: split::Span::of(counter, raw),
                counter_position,
                counter_index: None,
                kind,
                elements,
                encoding,
            })
    }

    pub fn axes(self, raw: &[u8]) -> impl Iterator<Item = usize> + Clone + '_ {
        fixed::axes_iter(self.dimensions.name(raw))
    }
}

pub(super) fn qualify(branches: &mut split::Inventory, count: usize, raw: &[u8]) {
    for i in 0..count {
        let mut branch = branches.as_slice()[i];
        let Some(mut leaf) = branch.counted else {
            continue;
        };
        leaf.counter_index = branches.as_slice()[..count].iter().position(|source| {
            source.readable
                && source.element.is_none()
                && source.counter.is_some_and(|counter| {
                    counter.position == leaf.counter_position
                        && counter.name.name(raw) == leaf.counter_name.name(raw)
                })
        });
        branch.readable = leaf.counter_index.is_some();
        branch.counted = branch.readable.then_some(leaf);
        branches.set(i, branch);
    }
}

pub(super) fn decode<S: ByteSource>(
    reader: &BatchReader<'_, S>,
    leaf: CountedLeaf,
    rows: usize,
    window: &mut ReadWindow<'_>,
) -> Result<EventBatch, Error> {
    let metadata = &reader.metadata;
    let branches = metadata.branches.as_slice();
    let counter_index = leaf.counter_index.expect("qualified counter");
    let counter = branches[counter_index];
    let maximum = counter.counter.expect("qualified counter evidence").maximum;
    let data = branches[reader.physical.index];
    let budget = reader.file.memory_budget();
    let charge = EventBatch::reserve_control(&budget)?;
    let mut offsets = BudgetArray::filled(&budget, rows + 1, 0usize, metadata.key_offset)?;
    let width = leaf.encoding.width(leaf.kind.width());
    let stride = leaf.elements * width;
    let mut total = 0usize;

    reader.visit_entries(
        counter,
        counter.scalar_layout(4),
        rows,
        window,
        None,
        |basket, entry, row, range| {
            let bytes = &basket.raw[range.clone()];
            // A signed counter has a nonnegative stored maximum. Negative
            // signed values decode above that maximum as unsigned words.
            let count = u32::from_be_bytes(bytes.try_into().map_err(|_| {
                entry_error(
                    reader,
                    basket,
                    counter_index,
                    entry,
                    range.clone(),
                    "invalid counted leaf counter width",
                )
            })?);
            let next = usize::try_from(count)
                .ok()
                .filter(|&count| count <= maximum as usize)
                .filter(|&count| {
                    count
                        .checked_mul(stride)
                        .is_some_and(|bytes| bytes <= i32::MAX as usize)
                })
                .and_then(|count| total.checked_add(count))
                .filter(|&limit| limit.checked_mul(stride).is_some())
                .ok_or_else(|| {
                    entry_error(
                        reader,
                        basket,
                        counter_index,
                        entry,
                        range,
                        "invalid counted leaf entry count",
                    )
                })?;
            total = next;
            offsets.as_mut_slice()[row + 1] = total;
            Ok(())
        },
    )?;

    let mut values = PrimitiveColumn::new(&budget, leaf.kind, total * leaf.elements)?;
    reader.visit_entries(
        data,
        BasketEntries::PossiblyEmpty,
        rows,
        window,
        None,
        |basket, entry, row, range| {
            let start = offsets.as_slice()[row];
            let stop = offsets.as_slice()[row + 1];
            if range.len() != (stop - start) * stride {
                return Err(entry_error(
                    reader,
                    basket,
                    reader.physical.index,
                    entry,
                    range,
                    "counted leaf byte extent differs from counter",
                ));
            }
            for (index, raw) in basket.raw[range.clone()].chunks_exact(width).enumerate() {
                let value = leaf.encoding.decode(leaf.kind, raw).map_err(|error| {
                    entry_error(
                        reader,
                        basket,
                        reader.physical.index,
                        entry,
                        range.start + index * width..range.start + (index + 1) * width,
                        error.context,
                    )
                })?;
                values.set(start * leaf.elements + index, value);
            }
            Ok(())
        },
    )?;

    Ok(EventBatch::primitive_sequence(
        reader.field.clone(),
        reader.physical.clone(),
        reader.next,
        offsets,
        values,
        charge,
    ))
}

fn entry_error<S: ByteSource>(
    reader: &BatchReader<'_, S>,
    basket: &super::BasketRef<'_>,
    field_index: usize,
    entry: u64,
    range: Range<usize>,
    reason: &'static str,
) -> Error {
    let mut error = basket.attribute(Error::new(
        ErrorKind::Malformed,
        reason,
        basket.offset + range.start as u64,
        range.len() as u64,
    ));
    error.read_context = Some(crate::ReadContext {
        dataset_key_offset: reader.metadata.key_offset,
        field_index: Some(field_index),
        entries: Some(entry..entry + 1),
        accounting: reader.file.memory_budget().snapshot(),
    });
    error
}

impl CountedLeaf {
    /// An explicit group has already read and checked the exact counter.
    /// Read one primitive without allocating offsets and a column for the event.
    pub(super) fn element<S: ByteSource>(
        self,
        reader: &BatchReader<'_, S>,
        window: &mut ReadWindow<'_>,
        len: usize,
        index: usize,
    ) -> Result<Option<crate::ScalarValue>, Error> {
        if self.elements != 1 {
            return Ok(None);
        }
        let width = self.encoding.width(self.kind.width());
        let field = reader.physical.index;
        let mut value = None;
        reader.visit_entries(
            reader.metadata.branches.as_slice()[field],
            BasketEntries::PossiblyEmpty,
            1,
            window,
            None,
            |basket, entry, _, range| {
                if index >= len || len.checked_mul(width) != Some(range.len()) {
                    return Err(entry_error(
                        reader,
                        basket,
                        field,
                        entry,
                        range,
                        "counted leaf byte extent differs from counter",
                    ));
                }
                let begin = range.start + index * width;
                let raw = &basket.raw[begin..begin + width];
                value = Some(self.encoding.decode(self.kind, raw).map_err(|e| {
                    entry_error(
                        reader,
                        basket,
                        field,
                        entry,
                        begin..begin + width,
                        e.context,
                    )
                })?);
                Ok(())
            },
        )?;
        Ok(value)
    }
}
