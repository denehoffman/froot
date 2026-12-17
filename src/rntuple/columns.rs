use super::{
    RNTupleAliasColumn, RNTupleColumnId, RNTupleFieldId, RNTupleFieldRole, RNTuplePhysicalColumn,
    layout::Field, wire::Wire,
};
use crate::{Error, MemoryBudget, PrimitiveType, resources::BudgetArray};

#[derive(Clone, Copy, Default)]
struct Span {
    start: usize,
    len: usize,
    width: usize,
}

pub(super) struct ColumnRoutes {
    order: BudgetArray<usize>,
    fields: BudgetArray<Span>,
}

pub(super) struct ColumnSet<'a> {
    pub(super) ids: &'a [usize],
    pub(super) width: usize,
}

impl ColumnSet<'_> {
    pub(super) fn representations(&self) -> impl ExactSizeIterator<Item = &[usize]> {
        self.ids.chunks_exact(self.width.max(1))
    }
}

impl ColumnRoutes {
    pub(super) fn build(
        budget: &MemoryBudget,
        wire: &Wire<'_>,
        bytes: &[u8],
        fields: &[Field],
        columns: &[RNTuplePhysicalColumn],
        aliases: &[RNTupleAliasColumn],
    ) -> Result<Option<Self>, Error> {
        if aliases.is_empty()
            && fields.iter().all(|field| field.projection.is_none())
            && columns
                .iter()
                .all(|column| column.representation_index == 0)
        {
            return Ok(None);
        }
        let mut order = BudgetArray::filled(budget, columns.len(), 0usize, wire.offset())?;
        for (i, index) in order.as_mut_slice().iter_mut().enumerate() {
            *index = i;
        }
        order
            .as_mut_slice()
            .sort_unstable_by_key(|&index| (columns[index].field.index(), index));
        let mut routes = Self {
            order,
            fields: BudgetArray::filled(budget, fields.len(), Span::default(), wire.offset())?,
        };
        let mut start = 0;
        let order = routes.order.as_slice();
        while start < order.len() {
            let field = columns[order[start]].field.index() as usize;
            if fields[field].projection.is_some() {
                return Err(wire.bad("RNTuple projected field owns a physical column"));
            }
            let len =
                order[start..].partition_point(|&id| columns[id].field.index() as usize == field);
            let ids = &order[start..start + len];
            let width = ids
                .iter()
                .take_while(|&&id| columns[id].representation_index == 0)
                .count();
            if width == 0
                || !len.is_multiple_of(width)
                || ids
                    .iter()
                    .enumerate()
                    .any(|(i, &id)| usize::from(columns[id].representation_index) != i / width)
            {
                return Err(wire.bad("RNTuple field has inconsistent column representations"));
            }
            routes.fields.as_mut_slice()[field] = Span { start, len, width };
            start += len;
        }
        routes.validate_projections(budget, wire, bytes, fields, aliases)?;
        Ok(Some(routes))
    }

    pub(super) fn field(&self, field: RNTupleFieldId) -> ColumnSet<'_> {
        let span = self.fields.as_slice()[field.index() as usize];
        ColumnSet {
            ids: &self.order.as_slice()[span.start..span.start + span.len],
            width: span.width,
        }
    }

    fn validate_projections(
        &self,
        budget: &MemoryBudget,
        wire: &Wire<'_>,
        bytes: &[u8],
        fields: &[Field],
        aliases: &[RNTupleAliasColumn],
    ) -> Result<(), Error> {
        let mut used = BudgetArray::filled(budget, fields.len(), 0usize, wire.offset())?;
        for alias in aliases {
            let field = fields
                .get(alias.field.index() as usize)
                .ok_or_else(|| wire.bad("RNTuple alias has an invalid field ID"))?;
            let source = field
                .projection
                .ok_or_else(|| wire.bad("RNTuple alias belongs to an ordinary field"))?;
            let physical = self.field(source);
            let seen = &mut used.as_mut_slice()[alias.field.index() as usize];
            let slot = if cardinality(field.type_name.bytes(bytes)).is_some() {
                seen.checked_mul(physical.width)
            } else {
                Some(*seen)
            };
            if slot.and_then(|i| physical.ids.get(i)).copied()
                != Some(alias.physical.index() as usize)
            {
                return Err(wire.bad("RNTuple alias does not match its source column and position"));
            }
            *seen += 1;
        }
        for (field, &used) in fields.iter().zip(used.as_slice()) {
            let Some(source_id) = field.projection else {
                continue;
            };
            let source = &fields[source_id.index() as usize];
            let cardinality = cardinality(field.type_name.bytes(bytes)).is_some();
            if source.projection.is_some()
                || (cardinality && source.role != RNTupleFieldRole::Collection)
                || (!cardinality && source.role != field.role)
                || (!cardinality
                    && matches!(
                        field.role,
                        RNTupleFieldRole::Plain | RNTupleFieldRole::Streamer
                    )
                    && source.type_name.bytes(bytes) != field.type_name.bytes(bytes))
            {
                return Err(wire.bad("incompatible RNTuple projection source field"));
            }
            if ancestry(fields, field)
                .chain(ancestry(fields, source))
                .any(|field| field.repetitions.is_some() || field.role == RNTupleFieldRole::Variant)
            {
                return Err(wire.bad("RNTuple projection crosses a fixed array or variant"));
            }
            let collections = |field| {
                ancestry(fields, field)
                    .skip(1)
                    .filter(|f| f.role == RNTupleFieldRole::Collection)
            };
            if collections(field)
                .map(|f| f.projection.unwrap_or(f.id))
                .ne(collections(source).map(|f| f.id))
            {
                return Err(
                    wire.bad("RNTuple projection does not share its source collection path")
                );
            }
            let physical = self.field(source_id);
            let expected = if cardinality {
                physical.representations().len()
            } else {
                physical.ids.len()
            };
            if used != expected || (cardinality && expected == 0) {
                return Err(wire.bad("RNTuple projection is missing source column aliases"));
            }
        }
        Ok(())
    }
}

fn ancestry<'a>(fields: &'a [Field], field: &'a Field) -> impl Iterator<Item = &'a Field> {
    std::iter::successors(Some(field), |field| {
        field.parent.map(|id| &fields[id.index() as usize])
    })
}

pub(super) fn belongs_to(fields: &[Field], field: RNTupleFieldId, root: usize) -> bool {
    ancestry(fields, &fields[field.index() as usize]).any(|field| field.id.index() as usize == root)
}

pub(super) fn cardinality(name: &[u8]) -> Option<PrimitiveType> {
    match name {
        b"ROOT::RNTupleCardinality<std::uint32_t>" => Some(PrimitiveType::U32),
        b"ROOT::RNTupleCardinality<std::uint64_t>" => Some(PrimitiveType::U64),
        _ => None,
    }
}

pub(super) fn parse_aliases(
    wire: &mut Wire<'_>,
    budget: &MemoryBudget,
) -> Result<BudgetArray<RNTupleAliasColumn>, Error> {
    let (mut list, count) = wire.list(16)?;
    let mut aliases =
        BudgetArray::filled(budget, count, RNTupleAliasColumn::default(), list.offset())?;
    for alias in aliases.as_mut_slice() {
        let mut record = list.record()?;
        alias.physical = RNTupleColumnId(record.u32()?);
        alias.field = RNTupleFieldId(record.u32()?);
    }
    Ok(aliases)
}
