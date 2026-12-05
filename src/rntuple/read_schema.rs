use super::{
    BYTE_COLUMN, CHAR_COLUMN, MAX_VARIANT_CASES, RNTupleFieldRole, RNTuplePhysicalColumn,
    RNTupleStreamedClass, SWITCH_COLUMN,
    columns::cardinality,
    index::IndexEncoding,
    layout::{Field, Header, StreamerInfo},
    native::Native,
    variant_child_name,
};
use crate::{
    DecoderRegistry, Error, ErrorKind, MemoryBudget, PreparedDecoder, PrimitiveType, RootFile,
    Schema, Shape, io::ByteSource, resources::BudgetArray,
};
use std::ops::Range;

#[derive(Clone, Copy, Default)]
struct Mapping {
    column: Option<RNTuplePhysicalColumn>,
    second: Option<RNTuplePhysicalColumn>,
    child: Option<usize>,
    sibling: Option<usize>,
    multiple: bool,
}

impl Mapping {
    fn add(&mut self, column: RNTuplePhysicalColumn) {
        if self.column.is_none() {
            self.column = Some(column);
        } else {
            self.multiple |= self.second.replace(column).is_some();
        }
    }
}

fn admits_representation(
    field: Field,
    bytes: &[u8],
    ids: &[usize],
    columns: &[RNTuplePhysicalColumn],
) -> bool {
    let name = field.type_name.bytes(bytes);
    let code = |id: usize| columns[id].type_code;
    match (field.role, ids) {
        (_, &[id]) if cardinality(name).is_some() => IndexEncoding::from_code(code(id)).is_some(),
        (RNTupleFieldRole::Collection, &[id]) => IndexEncoding::from_code(code(id)).is_some(),
        (RNTupleFieldRole::Variant, &[id]) => code(id) == SWITCH_COLUMN,
        (RNTupleFieldRole::Plain, &[id]) => Native::from_column(code(id), name).is_some(),
        (RNTupleFieldRole::Plain, &[index, data]) => {
            name == b"std::string"
                && IndexEncoding::from_code(code(index)).is_some()
                && code(data) == CHAR_COLUMN
        }
        (RNTupleFieldRole::Streamer, &[index, data]) => {
            field.streamed_metadata(bytes).is_some()
                && IndexEncoding::from_code(code(index)).is_some()
                && code(data) == BYTE_COLUMN
        }
        _ => false,
    }
}

#[derive(Clone, Copy)]
pub(super) struct FixedSelection {
    pub(super) column: RNTuplePhysicalColumn,
    pub(super) native: Native,
    pub(super) elements: usize,
}

impl FixedSelection {
    pub(super) fn encoding(self, code: u16) -> Option<Native> {
        if code == self.native.code {
            Some(self.native)
        } else {
            Native::from_column(code, self.native.name)
        }
    }

    pub(super) fn element_range(self, entries: Range<u64>) -> Range<u64> {
        // Schema binding checked the product for the complete entry range.
        entries.start * self.elements as u64..entries.end * self.elements as u64
    }
}

#[derive(Clone, Copy)]
pub(super) struct ByteColumns {
    pub(super) index: RNTuplePhysicalColumn,
    pub(super) bytes: RNTuplePhysicalColumn,
}

#[derive(Clone, Copy)]
pub(super) enum Selection {
    Fixed(FixedSelection),
    Bytes(ByteColumns),
    Streamed(ByteColumns, usize),
    Record(RNTuplePhysicalColumn),
    Sequence(RNTuplePhysicalColumn),
    Optional(RNTuplePhysicalColumn),
    Variant(RNTuplePhysicalColumn),
    Cardinality(RNTuplePhysicalColumn, PrimitiveType),
    PrimitiveSequence {
        index: RNTuplePhysicalColumn,
        child: FixedSelection,
    },
}

impl Selection {
    pub(super) fn primary(self) -> RNTuplePhysicalColumn {
        match self {
            Self::Fixed(fixed) => fixed.column,
            Self::Bytes(string) | Self::Streamed(string, _) => string.index,
            Self::Record(first)
            | Self::Sequence(first)
            | Self::Optional(first)
            | Self::Variant(first) => first,
            Self::PrimitiveSequence { index, .. } | Self::Cardinality(index, _) => index,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct BoundField {
    selection: Option<Selection>,
    axes: (usize, usize),
    depth: usize,
}

#[derive(Clone, Copy, Default)]
pub(super) struct LogicalField {
    pub(super) source: usize,
    pub(super) selection: Option<Selection>,
    child: Option<usize>,
}

pub(super) struct ReadSchema {
    pub(super) schema: Schema,
    pub(super) fields: BudgetArray<LogicalField>,
    pub(super) decoders: BudgetArray<Option<PreparedDecoder>>,
}

impl ReadSchema {
    pub(super) fn build<S: ByteSource>(
        file: &RootFile<S>,
        header: &mut Header,
        offset: u64,
        entries: u64,
        registry: Option<&DecoderRegistry>,
    ) -> Result<Self, Error> {
        let info = header.streamer_info.take();
        let stored = header.fields.as_slice();
        let bytes = header.bytes.as_slice();
        let budget = file.memory_budget();
        let decoders = prepare_decoders(info, stored, bytes, &budget, registry)?;
        let count = stored.len();
        let mut mapping = BudgetArray::filled(&budget, count, Mapping::default(), offset)?;
        let physical = header.columns.as_slice();
        if let Some(routes) = &header.routes {
            for (&field, relation) in stored.iter().zip(mapping.as_mut_slice()) {
                file.check_cancelled("binding RNTuple schema columns", offset)?;
                let set = routes.field(field.projection.unwrap_or(field.id));
                let chosen = set
                    .representations()
                    .find(|ids| admits_representation(field, bytes, ids, physical))
                    .or_else(|| set.representations().next());
                if let Some(ids) = chosen {
                    if cardinality(field.type_name.bytes(bytes)).is_some() {
                        relation.add(physical[ids[0]]);
                    } else {
                        for &id in ids {
                            relation.add(physical[id]);
                        }
                    }
                }
            }
        } else {
            for &column in physical {
                file.check_cancelled("binding RNTuple schema columns", offset)?;
                mapping.as_mut_slice()[column.field.index() as usize].add(column);
            }
        }
        let mut root = None;
        for (i, field) in stored.iter().enumerate().rev() {
            let map = mapping.as_mut_slice();
            map[i].sibling = if let Some(parent) = field.parent {
                map[parent.index() as usize].child.replace(i)
            } else {
                root.replace(i)
            };
        }
        let mapping = mapping.as_slice();
        let siblings = |first| std::iter::successors(first, |&at: &usize| mapping[at].sibling);
        let mut bound = BudgetArray::filled(&budget, count, BoundField::default(), offset)?;
        let mut axes = BudgetArray::filled(&budget, count, 0usize, offset)?;
        let mut used = 0;
        let invalid = || {
            Error::new(
                ErrorKind::Malformed,
                "invalid RNTuple fixed array extent",
                offset,
                0,
            )
        };
        for (i, field) in stored.iter().enumerate().rev() {
            file.check_cancelled("binding RNTuple fields", offset)?;
            if field
                .parent
                .is_some_and(|parent| stored[parent.index() as usize].repetitions.is_some())
            {
                continue;
            }
            let binding = &bound.as_slice();
            let relation = mapping[i];
            let mut depth = 0;
            let mut span = (used, used);
            let selection = if field.role == RNTupleFieldRole::Streamer {
                match (relation.column, relation.second) {
                    (Some(index), Some(data))
                        if field.parent.is_none()
                            && decoders.as_slice().get(i).is_some_and(Option::is_some)
                            && relation.child.is_none()
                            && !relation.multiple
                            && IndexEncoding::from_code(index.type_code).is_some()
                            && data.type_code == BYTE_COLUMN =>
                    {
                        Some(Selection::Streamed(ByteColumns { index, bytes: data }, i))
                    }
                    _ => None,
                }
            } else if let Some(kind) = cardinality(field.type_name.bytes(bytes))
                && field.projection.is_some()
                && field.is_plain_v0()
            {
                relation
                    .column
                    .filter(|column| IndexEncoding::from_code(column.type_code).is_some())
                    .filter(|_| relation.child.is_none() && field.repetitions.is_none())
                    .map(|column| Selection::Cardinality(column, kind))
            } else if field.is_plain_v0() {
                let fixed = resolve(
                    header,
                    mapping,
                    i,
                    &mut axes.as_mut_slice()[used..],
                    invalid,
                )?;
                if let Some((Selection::Fixed(fixed), _)) = fixed
                    && field.parent.is_none()
                    && entries.checked_mul(fixed.elements as u64).is_none()
                {
                    return Err(invalid());
                }
                fixed.map(|(selection, len)| {
                    used += len;
                    span.1 = used;
                    selection
                })
            } else if field.is_composite_v0(RNTupleFieldRole::Record) && relation.column.is_none() {
                let mut first = None::<RNTuplePhysicalColumn>;
                for child in siblings(relation.child) {
                    let Some(selected) = binding[child].selection else {
                        first = None;
                        break;
                    };
                    let column = selected.primary();
                    if first.is_none_or(|old| column.id.index() < old.id.index()) {
                        first = Some(column);
                    }
                    depth = depth.max(binding[child].depth + 1);
                }
                first.map(Selection::Record)
            } else if field.is_composite_v0(RNTupleFieldRole::Variant)
                && field.type_name.bytes(bytes).starts_with(b"std::variant<")
                && !relation.multiple
                && relation.second.is_none()
            {
                relation
                    .column
                    .filter(|column| {
                        if column.type_code != SWITCH_COLUMN || relation.child.is_none() {
                            return false;
                        }
                        for (index, child) in siblings(relation.child).enumerate() {
                            if index == MAX_VARIANT_CASES
                                || binding[child].selection.is_none()
                                || stored[child].name.bytes(bytes)
                                    != variant_child_name(index, &mut [0; 4])
                            {
                                return false;
                            }
                            depth = depth.max(binding[child].depth + 1);
                        }
                        true
                    })
                    .map(Selection::Variant)
            } else if field.is_composite_v0(RNTupleFieldRole::Collection)
                && (field.type_name.bytes(bytes).starts_with(b"std::vector<")
                    || field.type_name.bytes(bytes).starts_with(b"std::optional<"))
                && !relation.multiple
                && relation.second.is_none()
            {
                relation.child.and_then(|child| {
                    let column = relation.column?;
                    if mapping[child].sibling.is_some()
                        || stored[child].name.bytes(bytes) != b"_0"
                        || binding[child].selection.is_none()
                        || IndexEncoding::from_code(column.type_code).is_none()
                    {
                        return None;
                    }
                    depth = binding[child].depth + 1;
                    if field.type_name.bytes(bytes).starts_with(b"std::optional<") {
                        Some(Selection::Optional(column))
                    } else if let Some(Selection::Fixed(fixed)) = binding[child].selection {
                        span = binding[child].axes;
                        Some(Selection::PrimitiveSequence {
                            index: column,
                            child: fixed,
                        })
                    } else {
                        Some(Selection::Sequence(column))
                    }
                })
            } else {
                None
            };
            bound.as_mut_slice()[i] = BoundField {
                selection: (depth <= 64).then_some(selection).flatten(),
                axes: span,
                depth,
            };
        }
        let bound = bound.as_slice();
        let mut fields = BudgetArray::filled(&budget, count, LogicalField::default(), offset)?;
        let mut scopes = BudgetArray::filled(&budget, count + 1, (0usize, 0usize), offset)?;
        let mut next = 0;
        for source in siblings(root) {
            fields.as_mut_slice()[next] = LogicalField {
                source,
                selection: bound[source].selection,
                child: None,
            };
            next += 1;
        }
        scopes.as_mut_slice()[0] = (0, next);
        let mut nodes = 1;
        let mut at = 0;
        while at < next {
            let current = fields.as_slice()[at];
            let children = match current.selection {
                Some(Selection::Record(_) | Selection::Optional(_) | Selection::Variant(_)) => {
                    mapping[current.source].child.map(|first| (first, true))
                }
                Some(Selection::Sequence(_)) => {
                    let child = mapping[current.source].child.unwrap();
                    match bound[child].selection {
                        Some(Selection::Record(_)) => Some((mapping[child].child.unwrap(), true)),
                        _ => Some((child, false)),
                    }
                }
                _ => None,
            };
            if let Some((first, include_siblings)) = children {
                let start = next;
                for source in siblings(Some(first)) {
                    fields.as_mut_slice()[next] = LogicalField {
                        source,
                        selection: bound[source].selection,
                        child: None,
                    };
                    next += 1;
                    if !include_siblings {
                        break;
                    }
                }
                fields.as_mut_slice()[at].child = Some(nodes);
                scopes.as_mut_slice()[nodes] = (start, next - start);
                nodes += 1;
            }
            at += 1;
        }
        let mut schema = Schema::build_graph(
            &budget,
            header.name.bytes(bytes),
            &[],
            fields.as_slice()[..next].iter().map(|field| {
                let (start, end) = bound[field.source].axes;
                let shape = field.selection.map(|selection| match selection {
                    Selection::Fixed(fixed) if start == end => {
                        Shape::Primitive(fixed.native.primitive)
                    }
                    Selection::Fixed(fixed) => Shape::FixedArray(fixed.native.primitive),
                    Selection::Bytes(_) => Shape::Bytes,
                    Selection::Record(_) | Selection::Streamed(..) => Shape::Record,
                    Selection::Optional(_) => Shape::Optional,
                    Selection::Variant(_) => Shape::Variant,
                    Selection::Cardinality(_, kind) => Shape::Primitive(kind),
                    Selection::Sequence(_) | Selection::PrimitiveSequence { .. } => Shape::Sequence,
                });
                let evidence = stored[field.source].streamed_metadata(bytes);
                (
                    stored[field.source].name.bytes(bytes),
                    shape,
                    evidence.into_iter(),
                    field.child,
                    axes.as_slice()[start..end].iter().copied(),
                    match field.selection {
                        Some(Selection::PrimitiveSequence { child, .. }) => {
                            Some(child.native.primitive)
                        }
                        _ => None,
                    },
                )
            }),
            scopes.as_slice()[..nodes].iter().copied(),
        )?;
        for (i, field) in fields.as_slice()[..next].iter().enumerate() {
            if matches!(field.selection, Some(Selection::Sequence(_))) {
                let source = mapping[field.source].child.unwrap();
                if !matches!(bound[source].selection, Some(Selection::Record(_))) {
                    let first = scopes.as_slice()[field.child.unwrap()].0;
                    let shape = schema.shape_at(first).expect("admitted sequence element");
                    schema.set_direct_element(i, shape);
                }
            }
        }
        let schema = schema.attach_record_fields(
            &budget,
            fields.as_slice()[..schema.len()]
                .iter()
                .map(|field| match field.selection {
                    Some(Selection::Streamed(_, index)) => decoders.as_slice()[index]
                        .as_ref()
                        .map(PreparedDecoder::schema),
                    _ => None,
                }),
        )?;
        Ok(Self {
            schema,
            fields,
            decoders,
        })
    }

    pub(super) fn has_readable_fields(&self) -> bool {
        self.fields
            .as_slice()
            .iter()
            .any(|field| field.selection.is_some())
    }
}

fn prepare_decoders(
    info: Option<StreamerInfo>,
    fields: &[Field],
    bytes: &[u8],
    budget: &MemoryBudget,
    supplied: Option<&DecoderRegistry>,
) -> Result<BudgetArray<Option<PreparedDecoder>>, Error> {
    let candidates = || {
        fields
            .iter()
            .copied()
            .enumerate()
            .filter_map(|(index, field)| {
                let evidence = field.streamed_metadata(bytes)?;
                let builtin = RNTupleStreamedClass::from_descriptor(
                    evidence.name,
                    u32::from(evidence.version),
                    evidence.checksum,
                )
                .is_some();
                let registered = supplied.map_or(builtin, |registry| {
                    registry.has_registration(evidence.name, evidence.version, !builtin)
                });
                (field.parent.is_none() && registered).then_some((index, evidence))
            })
    };
    let Some(info) = info.filter(|_| candidates().next().is_some()) else {
        return BudgetArray::empty_slots(budget, 0);
    };
    let catalog = match info.parse() {
        Ok(catalog) => catalog,
        Err(error) if error.kind == ErrorKind::Unsupported => {
            return BudgetArray::empty_slots(budget, 0);
        }
        Err(error) => return Err(error),
    };
    let standard;
    let registry = if let Some(registry) = supplied {
        registry
    } else {
        standard = DecoderRegistry::standard();
        &standard
    };
    let mut decoders = BudgetArray::empty_slots(budget, fields.len())?;
    for (index, evidence) in candidates() {
        let plan = catalog
            .resolve(evidence.name, Some(evidence.version))
            .and_then(|source| {
                if evidence.checksum.is_some() && evidence.checksum != source.checksum() {
                    return Err(Error::codec(
                        ErrorKind::Unsupported,
                        "RNTuple streamed field checksum differs from its catalog",
                    ));
                }
                registry.prepare(source, budget, 0)
            });
        match plan {
            Ok(plan) => decoders.as_mut_slice()[index] = Some(plan),
            Err(error) if error.kind == ErrorKind::Unsupported => (),
            Err(error) => return Err(error),
        }
    }
    Ok(decoders)
}

fn resolve(
    header: &Header,
    mapping: &[Mapping],
    mut at: usize,
    axes: &mut [usize],
    invalid: impl Fn() -> Error,
) -> Result<Option<(Selection, usize)>, Error> {
    let fields = header.fields.as_slice();
    let bytes = header.bytes.as_slice();
    let mut depth = 0;
    loop {
        let field = fields[at];
        let physical = mapping[at];
        if !field.is_plain_v0()
            || physical.multiple
            || physical
                .child
                .is_some_and(|child| mapping[child].sibling.is_some())
        {
            return Ok(None);
        }
        let name = field.type_name.bytes(bytes);
        if let Some(column) = physical.column {
            if physical.child.is_some() || field.repetitions.is_some() {
                return Ok(None);
            }
            if let Some(second) = physical.second {
                return Ok((depth == 0
                    && name == b"std::string"
                    && IndexEncoding::from_code(column.type_code).is_some()
                    && second.type_code == CHAR_COLUMN)
                    .then_some((
                        Selection::Bytes(ByteColumns {
                            index: column,
                            bytes: second,
                        }),
                        0,
                    )));
            }
            let Some(native) = Native::from_column(column.type_code, name) else {
                return Ok(None);
            };
            let elements = axes[..depth]
                .iter()
                .try_fold(1usize, |size, &axis| size.checked_mul(axis))
                .ok_or_else(&invalid)?;
            elements
                .checked_mul(native.primitive.width())
                .ok_or_else(&invalid)?;
            return Ok(Some((
                Selection::Fixed(FixedSelection {
                    column,
                    native,
                    elements,
                }),
                depth,
            )));
        }
        let (Some(child), Some(repetitions)) = (physical.child, field.repetitions) else {
            return Ok(None);
        };
        // Repetition and the actual child link determine the axes and element source.
        if !(name.starts_with(b"std::array<") || name.ends_with(b"]"))
            || fields[child].name.bytes(bytes) != b"_0"
        {
            return Ok(None);
        }
        axes[depth] = usize::try_from(repetitions)
            .ok()
            .filter(|extent| *extent != 0)
            .ok_or_else(&invalid)?;
        depth += 1;
        at = child;
    }
}
