use super::{BasketCache, BasketEntries, BatchReader, Error, ErrorKind, EventBatch, PrimitiveType};
use super::{Branch, fixed, indexed_u64, split};
use crate::ScalarValue;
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
}

impl CountedLeaf {
    pub fn parse(
        name: &[u8],
        title: &[u8],
        raw: &[u8],
        kind: PrimitiveType,
        declared: usize,
        counter_position: usize,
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
    cache: &mut BasketCache,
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
    let width = leaf.kind.width();
    let stride = leaf.elements * width;
    let mut total = 0usize;

    visit(
        reader,
        counter,
        BasketEntries::Fixed(4),
        rows,
        cache,
        |basket, entry, range| {
            let bytes = &basket.raw.as_slice()[range.clone()];
            // A signed counter has a nonnegative stored maximum. Negative
            // signed values decode above that maximum as unsigned words.
            let count = u32::from_be_bytes(bytes.try_into().expect("validated counter width"));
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
            offsets.as_mut_slice()[(entry - reader.next) as usize + 1] = total;
            Ok(())
        },
    )?;

    let mut values = PrimitiveColumn::new(&budget, leaf.kind, total * leaf.elements)?;
    visit(
        reader,
        data,
        BasketEntries::PossiblyEmpty,
        rows,
        cache,
        |basket, entry, range| {
            let row = (entry - reader.next) as usize;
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
            for (index, raw) in basket.raw.as_slice()[range.clone()]
                .chunks_exact(width)
                .enumerate()
            {
                let value = ScalarValue::from_wire(leaf.kind, raw).map_err(|error| {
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

pub(super) fn visit<S: ByteSource>(
    reader: &BatchReader<'_, S>,
    branch: Branch,
    layout: BasketEntries,
    rows: usize,
    cache: &mut BasketCache,
    mut entry: impl FnMut(&super::LoadedBasket, u64, Range<usize>) -> Result<(), Error>,
) -> Result<(), Error> {
    let end = reader.next + rows as u64;
    let metadata = &reader.metadata;
    let mut visited = 0;
    for i in 0..branch.baskets {
        let start = indexed_u64(metadata, branch.basket_entries, i);
        let stop = indexed_u64(metadata, branch.basket_entries, i + 1);
        if stop <= reader.next || end <= start {
            continue;
        }
        let basket = cache.load(reader.file, metadata, branch, i, layout)?;
        for row in start.max(reader.next)..stop.min(end) {
            let index = (row - start) as usize;
            let range = if let BasketEntries::Fixed(width) = layout {
                let start = basket.view.key_bytes + index * width;
                start..start + width
            } else {
                basket.view.entry(basket.raw.as_slice(), index)
            };
            entry(&basket, row, range)?;
            visited += 1;
        }
        cache.keep(branch, i, layout, basket);
    }
    if visited != rows {
        return Err(Error::new(
            ErrorKind::Malformed,
            "incomplete basket entry coverage",
            metadata.key_offset,
            rows as u64,
        ));
    }
    Ok(())
}

fn entry_error<S: ByteSource>(
    reader: &BatchReader<'_, S>,
    basket: &super::LoadedBasket,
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
