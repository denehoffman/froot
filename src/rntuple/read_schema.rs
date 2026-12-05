use super::{
    CHAR_COLUMN, INDEX32_COLUMN, INDEX64_COLUMN, RNTuplePhysicalColumn, layout::Header,
    native::Native,
};
use crate::{Error, ErrorKind, RootFile, Schema, Shape, io::ByteSource, resources::BudgetArray};
use std::ops::Range;

#[derive(Clone, Copy, Default)]
struct Mapping {
    column: Option<RNTuplePhysicalColumn>,
    second: Option<RNTuplePhysicalColumn>,
    child: Option<usize>,
    multiple: bool,
}

#[derive(Clone, Copy)]
pub(super) struct FixedSelection {
    pub(super) column: RNTuplePhysicalColumn,
    pub(super) native: Native,
    pub(super) elements: usize,
}

impl FixedSelection {
    pub(super) fn element_range(self, entries: Range<u64>) -> Range<u64> {
        // Schema binding checked the product for the complete entry range.
        entries.start * self.elements as u64..entries.end * self.elements as u64
    }
}

#[derive(Clone, Copy)]
pub(super) struct StringColumns {
    pub(super) index: RNTuplePhysicalColumn,
    pub(super) bytes: RNTuplePhysicalColumn,
}

#[derive(Clone, Copy)]
pub(super) enum Selection {
    Fixed(FixedSelection),
    Bytes(StringColumns),
}

impl Selection {
    pub(super) fn primary(self) -> RNTuplePhysicalColumn {
        match self {
            Self::Fixed(fixed) => fixed.column,
            Self::Bytes(string) => string.index,
        }
    }
}

pub(super) struct ReadSchema {
    pub(super) schema: Schema,
    pub(super) columns: BudgetArray<Option<Selection>>,
}

impl ReadSchema {
    pub(super) fn build<S: ByteSource>(
        file: &RootFile<S>,
        header: &Header,
        key_offset: u64,
        entries: u64,
    ) -> Result<Self, Error> {
        let fields = header.fields.as_slice();
        let bytes = header.bytes.as_slice();
        let budget = file.memory_budget();
        let mut mapping =
            BudgetArray::filled(&budget, fields.len(), Mapping::default(), key_offset)?;
        for &column in header.columns.as_slice() {
            file.check_cancelled("binding RNTuple schema columns", key_offset)?;
            let relation = &mut mapping.as_mut_slice()[column.field.index() as usize];
            if relation.column.is_none() {
                relation.column = Some(column);
            } else {
                relation.multiple |= relation.second.replace(column).is_some();
            }
        }
        for field in fields {
            if let Some(parent) = field.parent {
                let relation = &mut mapping.as_mut_slice()[parent.index() as usize];
                relation.multiple |= relation.child.replace(field.id.index() as usize).is_some();
            }
        }
        let top = || fields.iter().filter(|field| field.parent.is_none());
        let count = top().count();
        let mut columns = BudgetArray::filled(&budget, count, None, key_offset)?;
        let mut ranges = BudgetArray::filled(&budget, count, (0usize, 0usize), key_offset)?;
        let mut axes = BudgetArray::filled(&budget, fields.len(), 0usize, key_offset)?;
        let mut used = 0;
        for ((root, selection), span) in
            top().zip(columns.as_mut_slice()).zip(ranges.as_mut_slice())
        {
            file.check_cancelled("binding native RNTuple fields", key_offset)?;
            let invalid = || {
                Error::new(
                    ErrorKind::Malformed,
                    "invalid RNTuple fixed array extent",
                    key_offset,
                    0,
                )
            };
            let Some((native, depth)) = resolve(
                header,
                mapping.as_slice(),
                root.id.index() as usize,
                &mut axes.as_mut_slice()[used..],
                invalid,
            )?
            else {
                continue;
            };
            if let Selection::Fixed(fixed) = native
                && entries.checked_mul(fixed.elements as u64).is_none()
            {
                return Err(invalid());
            }
            *selection = Some(native);
            *span = (used, used + depth);
            used += depth;
        }
        let schema = Schema::build_graph(
            &budget,
            header.name.bytes(bytes),
            &[],
            top().zip(columns.as_slice()).zip(ranges.as_slice()).map(
                |((field, selection), &(start, end))| {
                    let shape = selection.map(|selection| match selection {
                        Selection::Fixed(fixed) if start == end => {
                            Shape::Primitive(fixed.native.primitive)
                        }
                        Selection::Fixed(fixed) => Shape::FixedArray(fixed.native.primitive),
                        Selection::Bytes(_) => Shape::Bytes,
                    });
                    (
                        field.name.bytes(bytes),
                        shape,
                        std::iter::empty(),
                        None,
                        axes.as_slice()[start..end].iter().copied(),
                        None,
                    )
                },
            ),
            std::iter::once((0, count)),
        )?;
        Ok(Self { schema, columns })
    }

    pub(super) fn has_readable_fields(&self) -> bool {
        self.columns.as_slice().iter().any(Option::is_some)
    }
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
        if !field.is_plain_v0() || physical.multiple {
            return Ok(None);
        }
        let name = field.type_name.bytes(bytes);
        if let Some(column) = physical.column {
            if physical.child.is_some()
                || field.repetitions.is_some()
                || column.representation_index != 0
            {
                return Ok(None);
            }
            if let Some(second) = physical.second {
                return Ok((depth == 0
                    && name == b"std::string"
                    && matches!(column.type_code, INDEX32_COLUMN | INDEX64_COLUMN)
                    && second.type_code == CHAR_COLUMN
                    && second.representation_index == 0)
                    .then_some((
                        Selection::Bytes(StringColumns {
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
