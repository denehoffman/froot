use super::{BasketCache, BasketEntries, BatchReader, Branch, indexed_u64, split::Span};
use crate::io::ByteSource;
use crate::{Error, ErrorKind, EventBatch, FieldHandle, PrimitiveType, Shape, value};

#[derive(Clone, Copy)]
pub(super) struct Leaf {
    dimensions: Span,
    pub bytes: usize,
    offset: usize,
    kind: PrimitiveType,
}

impl Leaf {
    pub fn parse(
        name: &[u8],
        title: &[u8],
        raw: &[u8],
        kind: PrimitiveType,
        declared: usize,
        offset: usize,
    ) -> Option<Self> {
        let axes = title.strip_prefix(name)?;
        if name.is_empty() || name.iter().any(|byte| matches!(byte, b'[' | b']')) {
            return None;
        }
        let count = checked_extent(axes)?;
        (count == declared).then_some(Self {
            dimensions: Span::of(axes, raw),
            bytes: count.checked_mul(kind.width())?,
            offset,
            kind,
        })
    }

    pub fn is_array(self) -> bool {
        self.dimensions.len != 0
    }

    fn shape(self) -> Shape {
        if self.is_array() {
            Shape::FixedArray(self.kind)
        } else {
            Shape::Primitive(self.kind)
        }
    }
}

pub(super) fn checked_extent(mut rest: &[u8]) -> Option<usize> {
    let mut count = 1usize;
    while !rest.is_empty() {
        let (len, next) = axis(rest)?;
        count = count.checked_mul(len)?;
        rest = next;
    }
    Some(count)
}

fn axis(bytes: &[u8]) -> Option<(usize, &[u8])> {
    let digits = bytes.strip_prefix(b"[")?;
    let end = digits.iter().position(|&byte| byte == b']')?;
    let dimension = digits[..end].iter().try_fold(0usize, |value, &digit| {
        if !digit.is_ascii_digit() {
            return None;
        }
        value
            .checked_mul(10)?
            .checked_add(usize::from(digit - b'0'))
    })?;
    (dimension != 0).then_some((dimension, &digits[end + 1..]))
}

#[derive(Clone, Copy)]
pub(super) enum Layout {
    Leaf { source: usize, leaf: Leaf },
    Record { members: Span, bytes: usize },
}
impl Layout {
    pub fn shape(self) -> Shape {
        match self {
            Self::Leaf { leaf, .. } => leaf.shape(),
            Self::Record { .. } => Shape::Record,
        }
    }

    pub fn source(self, index: usize) -> usize {
        match self {
            Self::Leaf { source, .. } => source,
            Self::Record { .. } => index,
        }
    }

    pub fn members(self) -> Option<Span> {
        match self {
            Self::Leaf { .. } => None,
            Self::Record { members, .. } => Some(members),
        }
    }
}

pub(super) fn dimensions(
    layout: Option<Layout>,
    bytes: &[u8],
) -> impl Iterator<Item = usize> + Clone + '_ {
    let axes = match layout {
        Some(Layout::Leaf { leaf, .. }) => leaf.dimensions.name(bytes),
        _ => &[],
    };
    axes_iter(axes)
}

pub(super) fn axes_iter(mut rest: &[u8]) -> impl Iterator<Item = usize> + Clone + '_ {
    std::iter::from_fn(move || {
        let (extent, next) = axis(rest)?;
        rest = next;
        Some(extent)
    })
}

pub(super) fn member(
    bytes: &[u8],
    name: &[u8],
    leaf: Leaf,
    leaf_classes: u16,
    source: usize,
) -> Branch {
    let name = Span::of(name, bytes);
    Branch {
        name_start: name.start,
        name_len: name.len,
        leaf_classes,
        fixed: Some(Layout::Leaf { source, leaf }),
        readable: true,
        ..Branch::default()
    }
}

pub(super) fn distinct_names(branches: &[Branch], members: Span, bytes: &[u8]) -> bool {
    members.iter().enumerate().all(|(position, member)| {
        let name = branches[member].physical_name(bytes);
        branches[members.start..members.start + position]
            .iter()
            .all(|branch| branch.physical_name(bytes) != name)
    })
}

pub(super) fn decode<S: ByteSource>(
    reader: &BatchReader<'_, S>,
    selection: Layout,
    count: usize,
    cache: &mut BasketCache,
) -> Result<EventBatch, Error> {
    decode_selected(reader, selection, &reader.field, None, count, cache)
}

pub(super) fn decode_selected<S: ByteSource>(
    reader: &BatchReader<'_, S>,
    selection: Layout,
    field: &FieldHandle,
    sources: Option<&[usize]>,
    count: usize,
    cache: &mut BasketCache,
) -> Result<EventBatch, Error> {
    let metadata = &reader.metadata;
    let branches = metadata.branches.as_slice();
    let branch = branches[selection.source(reader.physical.index)];
    let width = match branch.fixed.expect("qualified fixed source") {
        Layout::Leaf { leaf, .. } => leaf.bytes,
        Layout::Record { bytes, .. } => bytes,
    };
    let budget = reader.file.memory_budget();
    let charge = EventBatch::reserve_control(&budget)?;
    let mut storage = value::RecordStorage::new(&budget, field.schema(), count)?;
    let end = reader.next + count as u64;
    let layout = BasketEntries::Fixed(width);
    let mut filled = 0;
    for i in 0..branch.baskets {
        let start = indexed_u64(metadata, branch.basket_entries, i);
        let stop = indexed_u64(metadata, branch.basket_entries, i + 1);
        if stop <= reader.next || end <= start {
            continue;
        }
        let basket = cache.load(reader.file, metadata, branch, i, layout)?;
        for entry in reader.next.max(start)..end.min(stop) {
            let at = basket.view.key_bytes + (entry - start) as usize * width;
            let bytes = &basket.raw.as_slice()[at..at + width];
            let row = (entry - reader.next) as usize;
            let mut assign = |field, leaf: Leaf| {
                let range = leaf.offset..leaf.offset + leaf.bytes;
                storage
                    .set_wire(field, row, leaf.kind, &bytes[range])
                    .map_err(|error| {
                        let mut error = basket.attribute(Error::new(
                            error.kind,
                            error.context,
                            basket.offset + (at + leaf.offset) as u64,
                            leaf.bytes as u64,
                        ));
                        error.read_context = Some(crate::ReadContext {
                            dataset_key_offset: metadata.key_offset,
                            field_index: Some(reader.physical.index),
                            entries: Some(entry..entry + 1),
                            accounting: budget.snapshot(),
                        });
                        error
                    })
            };
            match selection {
                Layout::Leaf { leaf, .. } => assign(0, leaf)?,
                Layout::Record { members, .. } => {
                    for output in 1..field.schema().field_count() {
                        let source = sources.map_or(output, |sources| sources[output]);
                        let member = members.start + source - 1;
                        let Some(Layout::Leaf { leaf, .. }) = branches[member].fixed else {
                            unreachable!("qualified record leaf");
                        };
                        assign(output, leaf)?;
                    }
                    storage.mark_record(0, row)?;
                }
            }
            filled += 1;
        }
        cache.keep(branch, i, layout, basket);
    }
    if filled != count {
        return Err(Error::new(
            ErrorKind::Malformed,
            "incomplete fixed branch entry coverage",
            metadata.key_offset,
            count as u64,
        ));
    }
    value::validate(&mut storage)?;
    Ok(EventBatch::structural(
        field.clone(),
        reader.physical.clone(),
        None,
        reader.next,
        count,
        storage,
        charge,
    ))
}
