use super::{FileWriter, WriteError, encode::LeafSpec};
use crate::resources::BudgetArray;
use crate::{
    BudgetBuffer, Error, ErrorKind, FieldType, MemoryBudget, PrimitiveSlice, PrimitiveType,
    RecordField, Schema,
};
use std::io::{Seek, Write};

/// A primitive leaf in an ordinary ROOT leaf list. Empty dimensions declare
/// a scalar; otherwise the dimensions are ordered outermost to innermost.
#[derive(Clone, Copy)]
pub struct FixedLeaf<'a> {
    pub name: &'a [u8],
    pub primitive: PrimitiveType,
    pub dimensions: &'a [usize],
}

/// Borrowed input in the corresponding leaf's exact native type.
#[derive(Clone, Copy)]
pub enum LeafValues<'a> {
    Scalar(PrimitiveSlice<'a>),
    FixedArray {
        dimensions: &'a [usize],
        values: PrimitiveSlice<'a>,
    },
}

impl<'a> From<crate::FixedArrayColumns<'a>> for LeafValues<'a> {
    fn from(value: crate::FixedArrayColumns<'a>) -> Self {
        Self::FixedArray {
            dimensions: value.dimensions(),
            values: value.values(),
        }
    }
}

impl<'a> LeafValues<'a> {
    fn parts(self) -> (&'a [usize], PrimitiveSlice<'a>) {
        match self {
            Self::Scalar(values) => (&[], values),
            Self::FixedArray { dimensions, values } => (dimensions, values),
        }
    }
}

#[derive(Clone, Copy)]
struct Leaf {
    at: usize,
    name_len: usize,
    title_len: usize,
    kind: PrimitiveType,
    elements: usize,
    offset: usize,
}

pub(super) struct Target {
    leaves: BudgetArray<Leaf>,
    pub width: usize,
    pub classes: u16,
}

fn invalid(reason: &'static str) -> Error {
    Error::codec(ErrorKind::InvalidRequest, reason)
}

impl Target {
    pub fn new(
        budget: &MemoryBudget,
        tree: &[u8],
        branch: &[u8],
        declared: &[FixedLeaf<'_>],
    ) -> Result<(Self, Schema, BudgetBuffer), Error> {
        if declared.is_empty() {
            return Err(invalid("empty fixed leaf list"));
        }
        let blank = Leaf {
            at: 0,
            name_len: 0,
            title_len: 0,
            kind: PrimitiveType::Bool,
            elements: 0,
            offset: 0,
        };
        let mut layout = BudgetArray::filled(budget, declared.len(), blank, 0)?;
        let mut fields = BudgetArray::filled(
            budget,
            declared.len(),
            RecordField {
                name: b"",
                value: FieldType::Primitive(PrimitiveType::Bool),
            },
            0,
        )?;
        let mut width = 0usize;
        let mut title_bytes = 0usize;
        let mut classes = 0;
        for (i, leaf) in declared.iter().enumerate() {
            if leaf.name.is_empty()
                || leaf
                    .name
                    .iter()
                    .any(|byte| matches!(byte, 0 | b':' | b'/' | b'[' | b']'))
                || declared[..i].iter().any(|other| other.name == leaf.name)
            {
                return Err(invalid("invalid or duplicate fixed leaf name"));
            }
            let elements = crate::schema::array_elements(leaf.dimensions.iter().copied())
                .ok_or_else(|| invalid("invalid fixed leaf dimensions"))?;
            let end = elements
                .checked_mul(leaf.primitive.width())
                .and_then(|bytes| width.checked_add(bytes))
                .filter(|&end| end <= i32::MAX as usize)
                .ok_or_else(|| invalid("fixed leaf-list row width exceeds ROOT limit"))?;
            let title_len = leaf
                .dimensions
                .iter()
                .try_fold(leaf.name.len(), |size, len| {
                    size.checked_add(len.ilog10() as usize + 3)
                })
                .ok_or_else(|| invalid("fixed leaf title exceeds ROOT limit"))?;
            layout.as_mut_slice()[i] = Leaf {
                at: title_bytes,
                name_len: leaf.name.len(),
                title_len,
                kind: leaf.primitive,
                elements,
                offset: width,
            };
            title_bytes = title_bytes
                .checked_add(title_len)
                .and_then(|total| total.checked_add(2 + usize::from(i + 1 != declared.len())))
                .filter(|&total| total <= 0x3fff_ffff)
                .ok_or_else(|| invalid("fixed leaf-list title exceeds ROOT limit"))?;
            width = end;
            classes |= leaf.primitive.leaf().class.mask();
            fields.as_mut_slice()[i] = RecordField {
                name: leaf.name,
                value: if leaf.dimensions.is_empty() {
                    FieldType::Primitive(leaf.primitive)
                } else {
                    FieldType::FixedArray(leaf.primitive, leaf.dimensions)
                },
            };
        }

        let mut title = budget.allocate_buffer(title_bytes)?;
        for (i, (leaf, declaration)) in layout.as_slice().iter().zip(declared).enumerate() {
            let from = leaf.at;
            let to = from + leaf.title_len;
            let buffer = title.as_mut_slice();
            buffer[from..from + leaf.name_len].copy_from_slice(declaration.name);
            let mut dimensions = &mut buffer[from + leaf.name_len..to];
            for dimension in declaration.dimensions {
                write!(dimensions, "[{dimension}]").expect("measured leaf title");
            }
            buffer[to..to + 2].copy_from_slice(&[b'/', leaf.kind.leaf().code]);
            if i + 1 != declared.len() {
                buffer[to + 2] = b':';
            }
        }

        let schema = if declared.len() == 1 && declared[0].name == branch {
            Schema::record(
                budget,
                tree,
                &[RecordField {
                    name: branch,
                    value: fields.as_slice()[0].value,
                }],
            )?
        } else {
            let members = Schema::record(budget, branch, fields.as_slice())?;
            Schema::record(
                budget,
                tree,
                &[RecordField {
                    name: branch,
                    value: FieldType::Record(&members),
                }],
            )?
        };
        Ok((
            Self {
                leaves: layout,
                width,
                classes,
            },
            schema,
            title,
        ))
    }

    pub fn specs<'a>(
        &'a self,
        title: &'a [u8],
    ) -> impl ExactSizeIterator<Item = LeafSpec<'a>> + Clone {
        self.leaves.as_slice().iter().map(move |leaf| {
            let target = leaf.kind.leaf();
            LeafSpec {
                name: &title[leaf.at..leaf.at + leaf.name_len],
                title: &title[leaf.at..leaf.at + leaf.title_len],
                class: target.class.name(),
                elements: leaf.elements,
                width: leaf.kind.width(),
                offset: leaf.offset,
                unsigned: target.unsigned,
                object: false,
            }
        })
    }

    pub fn len(&self) -> usize {
        self.leaves.as_slice().len()
    }
}

impl<W: Write + Seek> FileWriter<W> {
    /// Append columns in the declared leaf order, with exact dimensions and
    /// equal logical row counts. Each array column is flattened in row order.
    pub fn append_leaflist(&mut self, columns: &[LeafValues<'_>]) -> Result<(), WriteError> {
        self.check_open()?;
        let target = self
            .fixed
            .as_ref()
            .ok_or_else(|| self.preflight_error(invalid("writer has no fixed leaf-list target")))?;
        if columns.len() != target.len() {
            return Err(self.preflight_error(invalid("fixed leaf-list column count mismatch")));
        }
        let field = self.schema.field_at(0).expect("one leaf-list branch");
        let mut rows = None;
        let fields = field.children().unwrap_or_else(|| self.schema.fields());
        for ((input, layout), field) in columns.iter().zip(target.leaves.as_slice()).zip(fields) {
            let (dimensions, values) = input.parts();
            if values.kind() != layout.kind
                || dimensions != field.dimensions().unwrap_or(&[])
                || matches!(input, LeafValues::FixedArray { .. }) != field.dimensions().is_some()
                || !values.len().is_multiple_of(layout.elements)
            {
                return Err(
                    self.preflight_error(invalid("fixed leaf-list type or dimensions mismatch"))
                );
            }
            let count = values.len() / layout.elements;
            if rows.replace(count).is_some_and(|prior| prior != count) {
                return Err(
                    self.preflight_error(invalid("fixed leaf-list column entry extents differ"))
                );
            }
        }
        let rows = rows.expect("nonempty fixed leaf list");
        if rows == 0 {
            return Ok(());
        }
        self.preflight(rows)
            .map_err(|error| self.preflight_error(error))?;
        for row in 0..rows {
            self.check_cancelled("accepting fixed leaf-list entry")?;
            let target = self.fixed.as_ref().expect("checked fixed target");
            let output = &mut self.pending.as_mut_slice()[self.used..self.used + target.width];
            for (input, layout) in columns.iter().zip(target.leaves.as_slice()) {
                let (_, values) = input.parts();
                let width = layout.kind.width();
                let bytes = &mut output[layout.offset..layout.offset + layout.elements * width];
                for (i, bytes) in bytes.chunks_exact_mut(width).enumerate() {
                    values
                        .get(row * layout.elements + i)
                        .expect("validated leaf length")
                        .write_wire(bytes);
                }
            }
            self.used += target.width;
            self.pending_rows += 1;
            self.entries += 1;
            if self.pending_rows == self.target {
                self.flush_basket()?;
            }
        }
        self.check_cancelled("completing fixed leaf-list append")
    }
}
