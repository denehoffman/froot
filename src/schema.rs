//! Logical fields, checked batches, structural values and builders.
//!
//! Inspect [`Schema::fields`] to discover names and shapes. Bind a [`FieldHandle`]
//! once to access a column repeatedly in the same schema.

pub use crate::batch::{
    Column, EventBatch, EventRow, FixedArrayColumns, FixedArrayView, PrimitiveSequenceColumns,
    PrimitiveSequenceView,
};
pub use crate::primitive::{FieldValues, PrimitiveSlice, ScalarValue};
pub use crate::value::{
    BytesColumns, ChoiceColumns, ChoiceValue, MemberPath, OptionalColumns, RecordBuilder,
    RecordColumns, RecordView, SequenceBuilder, SequenceColumns, SequenceView,
};

use crate::resources::BudgetArray;
use crate::{BudgetBuffer, Error, ErrorKind, MemoryBudget, Reservation};
use std::rc::Rc;
mod selection;
pub(crate) use selection::MemberSelection;

/// The logical shape of a supported field. A field with an unknown layout
/// reports no shape during discovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Primitive(PrimitiveType),
    FixedArray(PrimitiveType),
    Record,
    Bytes,
    Sequence,
    Optional,
    Variant,
}
/// The scalar type of a value, including its exact width and signedness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimitiveType {
    Bool,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
}
impl PrimitiveType {
    pub(crate) const ALL: [Self; 11] = [
        Self::Bool,
        Self::I8,
        Self::U8,
        Self::I16,
        Self::U16,
        Self::I32,
        Self::U32,
        Self::I64,
        Self::U64,
        Self::F32,
        Self::F64,
    ];

    /// Width in bytes for an ordinary scalar of this type.
    pub const fn width(self) -> usize {
        match self {
            Self::Bool | Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::I64 | Self::U64 | Self::F64 => 8,
        }
    }
}

/// Logical construction input, independent of ROOT class identity or encoding.
#[derive(Clone, Copy)]
pub enum FieldType<'a> {
    Primitive(PrimitiveType),
    FixedArray(PrimitiveType, &'a [usize]),
    /// Sequence of primitive or fixed-array elements.
    PrimitiveSequence(PrimitiveType, &'a [usize]),
    Record(&'a Schema),
    Bytes,
    Sequence(&'a Schema),
    /// Sequence(Optional(Record)), preserving one indexed slot per source slot.
    SequenceOptional(&'a Schema),
    /// Optional value with one child field.
    Optional(&'a Schema),
    /// Ordered variant alternatives, each described by its own child field.
    Variant(&'a Schema),
}
/// One named field supplied to [`Schema::record`].
#[derive(Clone, Copy)]
pub struct RecordField<'a> {
    pub name: &'a [u8],
    pub value: FieldType<'a>,
}

/// Class evidence from the source's metadata encoding, distinct from a
/// logical value class. Version zero can identify a checksum-based frame;
/// an unavailable on-wire checksum is explicitly None.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetadataClass<'a> {
    pub name: &'a [u8],
    pub version: u16,
    pub checksum: Option<u32>,
}

#[derive(Clone, Copy, Default)]
struct Span {
    start: usize,
    len: usize,
}
#[derive(Clone, Copy, Default)]
struct RecordNode {
    fields: Span,
    optional: bool,
}
#[derive(Clone, Copy, Default)]
struct ClassEvidence {
    name: Span,
    version: u16,
    checksum: Option<u32>,
}

#[derive(Clone, Copy)]
struct Field {
    start: usize,
    len: usize,
    shape: Option<Shape>,
    classes: Span,
    dimensions: Span,
    primitive_element: Option<PrimitiveType>,
    direct_element: Option<Shape>,
    rntuple_record: RNTupleRecord,
    child: Option<usize>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum RNTupleRecord {
    #[default]
    Untyped,
    Pair,
    Other,
}
// Physical hints for a tree projection. A TLeafObject stores a class
// name, not a version. The writer resolves that name against its registry.
enum TreeBinding {
    Counter(usize),
    Object(BudgetBuffer),
}

struct SchemaData {
    names: BudgetBuffer,
    fields: BudgetArray<Field>,
    dataset_name_len: usize,
    classes: BudgetArray<ClassEvidence>,
    dataset_classes: Span,
    records: BudgetArray<RecordNode>,
    dimensions: BudgetArray<usize>,
    tree_bindings: Option<BudgetArray<Option<TreeBinding>>>,
    _charge: Reservation,
}

/// Validated immutable logical fields, with exact source name bytes.
#[derive(Clone)]
pub struct Schema {
    data: Rc<SchemaData>,
}
impl Schema {
    pub(crate) fn build<'a, 'c, I, C>(
        budget: &MemoryBudget,
        dataset_name: &[u8],
        dataset_classes: &[MetadataClass<'c>],
        fields: I,
    ) -> Result<Self, Error>
    where
        I: Iterator<Item = (&'a [u8], Option<Shape>, C)> + Clone,
        C: Iterator<Item = MetadataClass<'c>> + Clone,
    {
        let count = fields.clone().count();
        Self::build_graph(
            budget,
            dataset_name,
            dataset_classes,
            fields.map(|(name, shape, evidence)| {
                (
                    name,
                    shape,
                    evidence,
                    None,
                    std::iter::empty::<usize>(),
                    None,
                )
            }),
            std::iter::once((0, count)),
        )
    }
    pub(crate) fn build_graph<'a, 'c, I, C, D, R>(
        budget: &MemoryBudget,
        dataset_name: &[u8],
        dataset_classes: &[MetadataClass<'c>],
        fields: I,
        records: R,
    ) -> Result<Self, Error>
    where
        I: Iterator<
                Item = (
                    &'a [u8],
                    Option<Shape>,
                    C,
                    Option<usize>,
                    D,
                    Option<PrimitiveType>,
                ),
            > + Clone,
        C: Iterator<Item = MetadataClass<'c>> + Clone,
        D: Iterator<Item = usize> + Clone,
        R: ExactSizeIterator<Item = (usize, usize)>,
    {
        let count = fields.clone().count();
        let dataset_bytes = dataset_classes
            .iter()
            .try_fold(dataset_name.len(), |size, class| {
                size.checked_add(class.name.len())
            });
        let bytes = dataset_bytes
            .and_then(|size| {
                fields
                    .clone()
                    .try_fold(size, |size, (name, _, mut classes, _, _, _)| {
                        classes.try_fold(size.checked_add(name.len())?, |size, class| {
                            size.checked_add(class.name.len())
                        })
                    })
            })
            .ok_or_else(|| Error::new(ErrorKind::ResourceLimit, "schema name capacity", 0, 0))?;
        let class_count = fields
            .clone()
            .try_fold(dataset_classes.len(), |count, (_, _, classes, _, _, _)| {
                count.checked_add(classes.count())
            })
            .ok_or_else(|| Error::new(ErrorKind::ResourceLimit, "schema class capacity", 0, 0))?;
        let charge = budget.reserve(
            (std::mem::size_of::<SchemaData>() + 2 * std::mem::size_of::<usize>()) as u64,
        )?;
        let axes = fields
            .clone()
            .try_fold(0usize, |sum, (_, _, _, _, axes, _)| {
                sum.checked_add(axes.count())
            })
            .ok_or_else(dimension_overflow)?;
        let mut dimensions = DimensionArena::new(budget, axes)?;
        let mut arena = EvidenceArena {
            names: budget.allocate_buffer(bytes)?,
            classes: BudgetArray::filled(budget, class_count, ClassEvidence::default(), 0)?,
            name_at: 0,
            class_at: 0,
        };
        arena.name(dataset_name);
        let dataset_class_span = arena.classes(dataset_classes.iter().copied());
        let mut descriptors = BudgetArray::filled(
            budget,
            count,
            Field {
                start: 0,
                len: 0,
                shape: None,
                classes: Span::default(),
                dimensions: Span::default(),
                primitive_element: None,
                direct_element: None,
                rntuple_record: RNTupleRecord::Untyped,
                child: None,
            },
            0,
        )?;
        for (index, (name, shape, classes, child, axes, primitive_element)) in fields.enumerate() {
            let span = arena.name(name);
            let classes = arena.classes(classes);
            descriptors.as_mut_slice()[index] = Field {
                start: span.start,
                len: name.len(),
                shape,
                classes,
                dimensions: dimensions.append(axes),
                primitive_element,
                direct_element: None,
                rntuple_record: RNTupleRecord::Untyped,
                child,
            };
        }
        let mut nodes = BudgetArray::filled(budget, records.len(), RecordNode::default(), 0)?;
        for (node, (start, len)) in nodes.as_mut_slice().iter_mut().zip(records) {
            node.fields = Span { start, len };
        }
        Ok(Self {
            data: Rc::new(SchemaData {
                names: arena.names,
                fields: descriptors,
                dataset_name_len: dataset_name.len(),
                classes: arena.classes,
                dataset_classes: dataset_class_span,
                records: nodes,
                dimensions: dimensions.values,
                tree_bindings: None,
                _charge: charge,
            }),
        })
    }
    /// Construct a validated record graph from primitive fields and existing
    /// immutable records. No source class or schema evolution is inferred.
    pub fn record(
        budget: &MemoryBudget,
        name: &[u8],
        fields: &[RecordField<'_>],
    ) -> Result<Self, Error> {
        let bad = || {
            Error::new(
                ErrorKind::InvalidRequest,
                "record schema capacity or duplicate field",
                0,
                0,
            )
        };
        let mut field_count = fields.len();
        let mut node_count = 1usize;
        let mut byte_count = name.len();
        let mut axes = 0usize;
        for (i, field) in fields.iter().enumerate() {
            if fields[..i].iter().any(|other| other.name == field.name) {
                return Err(bad());
            }
            byte_count = byte_count.checked_add(field.name.len()).ok_or_else(bad)?;
            if let FieldType::FixedArray(kind, extents)
            | FieldType::PrimitiveSequence(kind, extents) = field.value
            {
                if (extents.is_empty() && matches!(field.value, FieldType::FixedArray(..)))
                    || array_elements(extents.iter().copied())
                        .and_then(|count| count.checked_mul(kind.width()))
                        .is_none()
                {
                    return Err(Error::codec(
                        ErrorKind::InvalidRequest,
                        "invalid primitive array dimensions",
                    ));
                }
                axes = axes
                    .checked_add(extents.len())
                    .ok_or_else(dimension_overflow)?;
            }
            if let FieldType::Record(child)
            | FieldType::Sequence(child)
            | FieldType::SequenceOptional(child)
            | FieldType::Optional(child)
            | FieldType::Variant(child) = field.value
            {
                if matches!(field.value, FieldType::Optional(_)) && child.len() != 1
                    || matches!(field.value, FieldType::Variant(_)) && child.is_empty()
                {
                    return Err(bad());
                }
                field_count = field_count
                    .checked_add(child.data.fields.as_slice().len())
                    .ok_or_else(bad)?;
                node_count = node_count
                    .checked_add(child.data.records.as_slice().len())
                    .ok_or_else(bad)?;
                byte_count = byte_count
                    .checked_add(child.data.names.len())
                    .ok_or_else(bad)?;
                axes = axes
                    .checked_add(child.data.dimensions.as_slice().len())
                    .ok_or_else(dimension_overflow)?;
            }
        }
        let charge = budget.reserve(
            (std::mem::size_of::<SchemaData>() + 2 * std::mem::size_of::<usize>()) as u64,
        )?;
        let mut dimensions = DimensionArena::new(budget, axes)?;
        let mut names = budget.allocate_buffer(byte_count)?;
        names.as_mut_slice()[..name.len()].copy_from_slice(name);
        let mut descriptors = BudgetArray::filled(
            budget,
            field_count,
            Field {
                start: 0,
                len: 0,
                shape: None,
                classes: Span::default(),
                dimensions: Span::default(),
                primitive_element: None,
                direct_element: None,
                rntuple_record: RNTupleRecord::Untyped,
                child: None,
            },
            0,
        )?;
        let mut records = BudgetArray::filled(budget, node_count, RecordNode::default(), 0)?;
        records.as_mut_slice()[0] = RecordNode {
            fields: Span {
                start: 0,
                len: fields.len(),
            },
            optional: false,
        };
        let mut name_at = name.len();
        let mut field_at = fields.len();
        let mut node_at = 1;
        for (i, field) in fields.iter().enumerate() {
            names.as_mut_slice()[name_at..name_at + field.name.len()].copy_from_slice(field.name);
            let mut descriptor = Field {
                start: name_at,
                len: field.name.len(),
                shape: None,
                classes: Span::default(),
                dimensions: Span::default(),
                primitive_element: None,
                direct_element: None,
                rntuple_record: RNTupleRecord::Untyped,
                child: None,
            };
            name_at += field.name.len();
            match field.value {
                FieldType::Primitive(p) => descriptor.shape = Some(Shape::Primitive(p)),
                FieldType::FixedArray(kind, extents) => {
                    descriptor.shape = Some(Shape::FixedArray(kind));
                    descriptor.dimensions = dimensions.append(extents.iter().copied());
                }
                FieldType::PrimitiveSequence(kind, extents) => {
                    descriptor.shape = Some(Shape::Sequence);
                    descriptor.primitive_element = Some(kind);
                    descriptor.dimensions = dimensions.append(extents.iter().copied());
                }
                FieldType::Bytes => descriptor.shape = Some(Shape::Bytes),
                FieldType::Record(child)
                | FieldType::Sequence(child)
                | FieldType::SequenceOptional(child)
                | FieldType::Optional(child)
                | FieldType::Variant(child) => {
                    descriptor.shape = Some(match field.value {
                        FieldType::Record(_) => Shape::Record,
                        FieldType::Optional(_) => Shape::Optional,
                        FieldType::Variant(_) => Shape::Variant,
                        _ => Shape::Sequence,
                    });
                    descriptor.child = Some(node_at);
                    let source = &child.data;
                    names.as_mut_slice()[name_at..name_at + source.names.len()]
                        .copy_from_slice(source.names.as_slice());
                    for (j, old) in source.fields.as_slice().iter().enumerate() {
                        descriptors.as_mut_slice()[field_at + j] = Field {
                            start: name_at + old.start,
                            len: old.len,
                            shape: old.shape,
                            classes: Span::default(),
                            dimensions: dimensions
                                .append(source.dimensions(old.dimensions).iter().copied()),
                            primitive_element: old.primitive_element,
                            direct_element: old.direct_element,
                            rntuple_record: old.rntuple_record,
                            child: old.child.map(|n| n + node_at),
                        };
                    }
                    for (j, old) in source.records.as_slice().iter().enumerate() {
                        records.as_mut_slice()[node_at + j] = RecordNode {
                            fields: Span {
                                start: field_at + old.fields.start,
                                len: old.fields.len,
                            },
                            optional: old.optional
                                || (j == 0
                                    && matches!(field.value, FieldType::SequenceOptional(_))),
                        };
                    }
                    name_at += source.names.len();
                    field_at += source.fields.as_slice().len();
                    node_at += source.records.as_slice().len();
                }
            }
            descriptors.as_mut_slice()[i] = descriptor;
        }
        Ok(Self {
            data: Rc::new(SchemaData {
                names,
                fields: descriptors,
                records,
                dimensions: dimensions.values,
                tree_bindings: None,
                dataset_name_len: name.len(),
                classes: BudgetArray::filled(budget, 0, ClassEvidence::default(), 0)?,
                dataset_classes: Span::default(),
                _charge: charge,
            }),
        })
    }
    pub(crate) fn leaf_selection(
        &self,
        budget: &MemoryBudget,
        field: &FieldHandle,
        dataset_classes: &[MetadataClass<'_>],
    ) -> Result<FieldHandle, Error> {
        let children = self
            .child(field.index)
            .map(|node| self.data.records.as_slice()[node].fields);
        let indices = std::iter::once(field.index).chain(
            children
                .into_iter()
                .flat_map(|span| span.start..span.start + span.len),
        );
        let schema = Self::build_graph(
            budget,
            self.dataset_name(),
            dataset_classes,
            indices.map(|index| {
                let descriptor = self.data.fields.as_slice()[index];
                (
                    self.data.field_name(&descriptor),
                    descriptor.shape,
                    self.data.class_evidence(descriptor.classes),
                    descriptor.child.map(|_| 1),
                    self.dimensions_at(index).iter().copied(),
                    descriptor.primitive_element,
                )
            }),
            [(0, 1), (1, children.map_or(0, |span| span.len))]
                [..1 + usize::from(children.is_some())]
                .iter()
                .copied(),
        )?;
        Ok(schema.field_at(0).expect("one leaf selection"))
    }
    /// Copy checked selection graphs in caller order. A structured selection
    /// owns a single-field projected schema, so its descendants keep one
    /// uniform translation into that selection's native storage.
    pub(crate) fn projection<'a, I>(
        budget: &MemoryBudget,
        name: &[u8],
        dataset_classes: &[MetadataClass<'_>],
        selected: I,
    ) -> Result<Self, Error>
    where
        I: Iterator<Item = &'a FieldHandle> + Clone,
    {
        Self::projection_with_names(
            budget,
            name,
            dataset_classes,
            selected.map(|field| (field, field.name())),
        )
    }

    /// Bind the name of a single-field codec's output to the physical field.
    pub(crate) fn name_codec_field(
        &self,
        budget: &MemoryBudget,
        dataset: &[u8],
        dataset_classes: &[MetadataClass<'_>],
        name: &[u8],
    ) -> Result<FieldHandle, Error> {
        let field = self
            .field_at(0)
            .expect("qualified single-field codec schema");
        let schema = Self::projection_with_names(
            budget,
            dataset,
            dataset_classes,
            std::iter::once((&field, name)),
        )?;
        Ok(schema.field_at(0).expect("one codec field"))
    }

    fn projection_with_names<'a>(
        budget: &MemoryBudget,
        name: &[u8],
        dataset_classes: &[MetadataClass<'_>],
        selected: impl Iterator<Item = (&'a FieldHandle, &'a [u8])> + Clone,
    ) -> Result<Self, Error> {
        let overflow = || Error::codec(ErrorKind::ResourceLimit, "projection schema capacity");
        let mut names = name.len();
        let mut classes = dataset_classes.len();
        let mut axes = 0usize;
        for class in dataset_classes {
            names = names.checked_add(class.name.len()).ok_or_else(overflow)?;
        }
        let roots = selected.clone().count();
        let mut field_count = roots;
        let mut node_count = 1usize;
        for (field, name) in selected.clone() {
            let source = &field.schema.data;
            let old = source.fields.as_slice()[field.index];
            if old.child.is_some() {
                debug_assert_eq!(field.schema.len(), 1);
                debug_assert_eq!(field.index, 0);
                field_count = field_count
                    .checked_add(source.fields.as_slice().len() - 1)
                    .ok_or_else(overflow)?;
                node_count = node_count
                    .checked_add(source.records.as_slice().len() - 1)
                    .ok_or_else(overflow)?;
            }
            for (part, len) in std::iter::once((&old, name.len())).chain(
                old.child
                    .into_iter()
                    .flat_map(|_| &source.fields.as_slice()[1..])
                    .map(|child| (child, child.len)),
            ) {
                names = names.checked_add(len).ok_or_else(overflow)?;
                axes = axes
                    .checked_add(part.dimensions.len)
                    .ok_or_else(dimension_overflow)?;
                for class in source.class_evidence(part.classes) {
                    names = names.checked_add(class.name.len()).ok_or_else(overflow)?;
                    classes = classes.checked_add(1).ok_or_else(overflow)?;
                }
            }
        }
        let charge = budget.reserve(
            (std::mem::size_of::<SchemaData>() + 2 * std::mem::size_of::<usize>()) as u64,
        )?;
        let mut dimensions = DimensionArena::new(budget, axes)?;
        let mut arena = EvidenceArena {
            names: budget.allocate_buffer(names)?,
            classes: BudgetArray::filled(budget, classes, ClassEvidence::default(), 0)?,
            name_at: 0,
            class_at: 0,
        };
        arena.name(name);
        let dataset_classes = arena.classes(dataset_classes.iter().copied());
        let mut fields = BudgetArray::filled(
            budget,
            field_count,
            Field {
                start: 0,
                len: 0,
                shape: None,
                classes: Span::default(),
                dimensions: Span::default(),
                primitive_element: None,
                direct_element: None,
                rntuple_record: RNTupleRecord::Untyped,
                child: None,
            },
            0,
        )?;
        let mut records = BudgetArray::filled(budget, node_count, RecordNode::default(), 0)?;
        records.as_mut_slice()[0].fields.len = roots;
        let mut field_at = roots;
        let mut node_at = 1;
        for (output, (field, name)) in selected.enumerate() {
            let source = &field.schema.data;
            let old = source.fields.as_slice()[field.index];
            let mut copy = |entry: Field, name: &[u8]| {
                let span = arena.name(name);
                Field {
                    start: span.start,
                    len: span.len,
                    shape: entry.shape,
                    classes: arena.classes(source.class_evidence(entry.classes)),
                    dimensions: dimensions
                        .append(source.dimensions(entry.dimensions).iter().copied()),
                    primitive_element: entry.primitive_element,
                    direct_element: entry.direct_element,
                    rntuple_record: entry.rntuple_record,
                    child: entry.child.map(|node| node_at + node - 1),
                }
            };
            fields.as_mut_slice()[output] = copy(old, name);
            if old.child.is_some() {
                let field_delta = field_at - 1;
                for &entry in &source.fields.as_slice()[1..] {
                    let name = &source.names.as_slice()[entry.start..entry.start + entry.len];
                    fields.as_mut_slice()[field_at] = copy(entry, name);
                    field_at += 1;
                }
                for &entry in &source.records.as_slice()[1..] {
                    records.as_mut_slice()[node_at] = RecordNode {
                        fields: Span {
                            start: entry.fields.start + field_delta,
                            len: entry.fields.len,
                        },
                        optional: entry.optional,
                    };
                    node_at += 1;
                }
            }
        }
        Ok(Self {
            data: Rc::new(SchemaData {
                names: arena.names,
                classes: arena.classes,
                fields,
                records,
                dimensions: dimensions.values,
                tree_bindings: None,
                dataset_name_len: name.len(),
                dataset_classes,
                _charge: charge,
            }),
        })
    }
    /// Fill record scopes for fields whose codec supplies a separate member graph.
    pub(crate) fn attach_record_fields<'a>(
        &self,
        budget: &MemoryBudget,
        additions: impl ExactSizeIterator<Item = Option<&'a Schema>> + Clone,
    ) -> Result<Self, Error> {
        debug_assert_eq!(additions.len(), self.len());
        if additions.clone().all(|child| child.is_none()) {
            return Ok(self.clone());
        }
        let mut field_count = self.field_count();
        let mut node_count = self.data.records.as_slice().len();
        let capacity = || Error::codec(ErrorKind::ResourceLimit, "attached record schema capacity");
        let mut offsets = BudgetArray::filled(budget, additions.len(), None, 0)?;
        for (slot, child) in offsets.as_mut_slice().iter_mut().zip(additions.clone()) {
            if let Some(child) = child {
                *slot = Some((field_count, node_count));
                field_count = field_count
                    .checked_add(child.field_count())
                    .ok_or_else(capacity)?;
                node_count = node_count
                    .checked_add(child.data.records.as_slice().len())
                    .ok_or_else(capacity)?;
            }
        }
        let attachments = || {
            additions
                .clone()
                .zip(offsets.as_slice().iter().copied())
                .filter_map(|(child, at)| child.zip(at))
        };
        let original = self
            .data
            .fields
            .as_slice()
            .iter()
            .copied()
            .enumerate()
            .map(|(i, field)| {
                let child = offsets
                    .as_slice()
                    .get(i)
                    .copied()
                    .flatten()
                    .map(|(_, node)| node)
                    .or(field.child);
                (self.data.as_ref(), field, child)
            });
        let nested = attachments().flat_map(|(child, (_, node_at))| {
            child
                .data
                .fields
                .as_slice()
                .iter()
                .copied()
                .map(move |field| {
                    (
                        child.data.as_ref(),
                        field,
                        field.child.map(|node| node_at + node),
                    )
                })
        });
        let fields = original.chain(nested);
        let nodes = self
            .data
            .records
            .as_slice()
            .iter()
            .copied()
            .chain(attachments().flat_map(|(child, (field_at, _))| {
                child
                    .data
                    .records
                    .as_slice()
                    .iter()
                    .copied()
                    .map(move |mut node| {
                        node.fields.start += field_at;
                        node
                    })
            }));
        let mut ranges = BudgetArray::filled(budget, node_count, (0, 0), 0)?;
        for (slot, node) in ranges.as_mut_slice().iter_mut().zip(nodes.clone()) {
            *slot = (node.fields.start, node.fields.len);
        }
        let classes = self.metadata_classes();
        let mut dataset_classes = BudgetArray::filled(
            budget,
            classes.len(),
            MetadataClass {
                name: b"",
                version: 0,
                checksum: None,
            },
            0,
        )?;
        for (slot, class) in dataset_classes.as_mut_slice().iter_mut().zip(classes) {
            *slot = class;
        }
        let mut merged = Self::build_graph(
            budget,
            self.dataset_name(),
            dataset_classes.as_slice(),
            fields.clone().map(|(data, field, child)| {
                (
                    data.field_name(&field),
                    field.shape,
                    data.class_evidence(field.classes),
                    child,
                    data.dimensions(field.dimensions).iter().copied(),
                    field.primitive_element,
                )
            }),
            ranges.as_slice().iter().copied(),
        )?;
        let data = Rc::get_mut(&mut merged.data).expect("new graph");
        for (output, (_, source, _)) in data.fields.as_mut_slice().iter_mut().zip(fields) {
            output.direct_element = source.direct_element;
            output.rntuple_record = source.rntuple_record;
        }
        for (output, source) in data.records.as_mut_slice().iter_mut().zip(nodes) {
            output.optional = source.optional;
        }
        Ok(merged)
    }

    pub fn fields(&self) -> Fields {
        self.fields_for(0)
    }
    pub(crate) fn fields_for(&self, node: usize) -> Fields {
        Fields {
            schema: self.clone(),
            span: self.data.records.as_slice()[node].fields,
            at: 0,
        }
    }
    /// Record members have unique names. Scan the descriptors and create
    /// a handle only for the match, including for nested record scopes.
    #[inline]
    pub(crate) fn member_named(&self, node: usize, name: &[u8]) -> Option<FieldHandle> {
        let span = self.data.records.as_slice()[node].fields;
        let fields = &self.data.fields.as_slice()[span.start..span.start + span.len];
        let at = fields
            .iter()
            .position(|field| field.len == name.len() && self.data.field_name(field) == name)?;
        Some(FieldHandle::in_schema(self, span.start + at))
    }
    pub(crate) fn member_index(&self, node: usize, position: usize) -> Option<usize> {
        let fields = self.data.records.as_slice()[node].fields;
        (position < fields.len).then(|| fields.start + position)
    }
    pub(crate) fn record_start(&self, node: usize) -> usize {
        self.data.records.as_slice()[node].fields.start
    }
    pub(crate) fn optional_node(&self, node: usize) -> bool {
        self.data.records.as_slice()[node].optional
    }
    pub(crate) fn row_bytes(&self) -> Result<usize, Error> {
        self.data
            .fields
            .as_slice()
            .iter()
            .try_fold(0usize, |sum, field| {
                let width = match field.shape {
                    Some(Shape::Primitive(primitive)) => primitive.width(),
                    Some(Shape::FixedArray(primitive)) => {
                        primitive.width()
                            * self
                                .data
                                .dimensions(field.dimensions)
                                .iter()
                                .product::<usize>()
                    }
                    _ => field.primitive_element.map_or(0, |_| size_of::<usize>()),
                };
                sum.checked_add(width).ok_or_else(|| {
                    Error::new(ErrorKind::ResourceLimit, "decoded record row width", 0, 0)
                })
            })
            .map(|bytes| bytes.max(1))
    }
    pub(crate) fn field_count(&self) -> usize {
        self.data.fields.as_slice().len()
    }
    pub(crate) fn primitive_at(&self, index: usize) -> Option<PrimitiveType> {
        match self.data.fields.as_slice()[index].shape {
            Some(Shape::Primitive(p)) => Some(p),
            _ => None,
        }
    }
    pub(crate) fn seq_storage(&self, index: usize) -> Option<(PrimitiveType, usize)> {
        let kind = self.data.fields.as_slice()[index].primitive_element?;
        Some((kind, self.dimensions_at(index).iter().product()))
    }
    pub(crate) fn single_bytes(&self) -> Option<FieldHandle> {
        let field = self.field_at(0)?;
        (self.len() == 1 && field.shape() == Some(Shape::Bytes)).then_some(field)
    }
    pub(crate) fn single_primitive_sequence(&self) -> Option<FieldHandle> {
        let field = self.field_at(0)?;
        (self.len() == 1 && field.sequence_primitive().is_some()).then_some(field)
    }
    pub(crate) fn single_record_sequence(&self) -> Option<FieldHandle> {
        let field = self.field_at(0)?;
        (self.len() == 1
            && field.shape() == Some(Shape::Sequence)
            && field.element_shape() == Some(Shape::Record))
        .then_some(field)
    }
    pub(crate) fn primitive_extent(&self, index: usize) -> Option<(PrimitiveType, usize)> {
        match self.shape_at(index)? {
            Shape::Primitive(kind) => Some((kind, 1)),
            Shape::FixedArray(kind) => Some((kind, self.dimensions_at(index).iter().product())),
            _ => None,
        }
    }
    pub(crate) fn dimensions_at(&self, index: usize) -> &[usize] {
        self.data
            .dimensions(self.data.fields.as_slice()[index].dimensions)
    }
    pub(crate) fn child(&self, index: usize) -> Option<usize> {
        self.data.fields.as_slice()[index].child
    }
    pub(crate) fn set_direct_element(&mut self, index: usize, shape: Shape) {
        Rc::get_mut(&mut self.data)
            .expect("unpublished schema")
            .fields
            .as_mut_slice()[index]
            .direct_element = Some(shape);
    }
    pub(crate) fn shape_at(&self, index: usize) -> Option<Shape> {
        self.data.fields.as_slice()[index].shape
    }
    pub(crate) fn active_in(&self, node: usize, index: usize) -> bool {
        let span = self.data.records.as_slice()[node].fields;
        if (span.start..span.start + span.len).contains(&index) {
            return true;
        }
        (span.start..span.start + span.len).any(|i| {
            self.shape_at(i) == Some(Shape::Record)
                && self.active_in(self.child(i).expect("record child"), index)
        })
    }
    pub(crate) fn contains(&self, node: usize, field: &FieldHandle) -> bool {
        let span = self.data.records.as_slice()[node].fields;
        self.owns(field) && (span.start..span.start + span.len).contains(&field.index)
    }
    pub fn len(&self) -> usize {
        self.data.records.as_slice()[0].fields.len
    }
    pub fn dataset_name(&self) -> &[u8] {
        &self.data.names.as_slice()[..self.data.dataset_name_len]
    }

    pub(crate) fn set_tree_bindings<'a>(
        &mut self,
        budget: &MemoryBudget,
        bindings: impl ExactSizeIterator<Item = (Option<usize>, Option<&'a [u8]>)> + Clone,
    ) -> Result<(), Error> {
        if !bindings
            .clone()
            .any(|(count, class)| count.is_some() || class.is_some())
        {
            return Ok(());
        }
        let mut stored = BudgetArray::empty_slots(budget, bindings.len())?;
        for (slot, (counter, object)) in stored.as_mut_slice().iter_mut().zip(bindings) {
            *slot = match (counter, object) {
                (Some(index), None) => Some(TreeBinding::Counter(index)),
                (None, Some(name)) => {
                    let mut bytes = budget.allocate_buffer(name.len())?;
                    bytes.as_mut_slice().copy_from_slice(name);
                    Some(TreeBinding::Object(bytes))
                }
                (None, None) => None,
                _ => {
                    return Err(Error::codec(
                        ErrorKind::InvalidRequest,
                        "object branch cannot have a leaf counter",
                    ));
                }
            };
        }
        Rc::get_mut(&mut self.data)
            .expect("unpublished tree schema")
            .tree_bindings = Some(stored);
        Ok(())
    }

    fn binding(&self, index: usize) -> Option<&TreeBinding> {
        self.data
            .tree_bindings
            .as_ref()?
            .as_slice()
            .get(index)?
            .as_ref()
    }

    pub(crate) fn tree_counter(&self, index: usize) -> Option<usize> {
        match self.binding(index)? {
            TreeBinding::Counter(counter) => Some(*counter),
            TreeBinding::Object(_) => None,
        }
    }

    pub(crate) fn tree_object(&self, index: usize) -> Option<&[u8]> {
        match self.binding(index)? {
            TreeBinding::Object(class) => Some(class.as_slice()),
            TreeBinding::Counter(_) => None,
        }
    }

    pub(crate) fn set_rntuple_record(&mut self, index: usize, name: &[u8]) {
        if !name.is_empty() {
            Rc::get_mut(&mut self.data)
                .expect("unpublished RNTuple schema")
                .fields
                .as_mut_slice()[index]
                .rntuple_record = if name.starts_with(b"std::pair<") {
                RNTupleRecord::Pair
            } else {
                RNTupleRecord::Other
            };
        }
    }

    pub(crate) fn copy_tree_leaves(
        &self,
        budget: &MemoryBudget,
        name: &[u8],
    ) -> Result<Self, Error> {
        let source = &self.data;
        let mut schema = Self::build_graph(
            budget,
            name,
            &[],
            source
                .fields
                .as_slice()
                .iter()
                .enumerate()
                .map(|(index, field)| {
                    (
                        source.field_name(field),
                        field.shape,
                        source.class_evidence(field.classes),
                        field.child,
                        self.dimensions_at(index).iter().copied(),
                        field.primitive_element,
                    )
                }),
            source
                .records
                .as_slice()
                .iter()
                .map(|node| (node.fields.start, node.fields.len)),
        )?;
        let data = Rc::get_mut(&mut schema.data).expect("unpublished tree schema");
        for (field, old) in data
            .fields
            .as_mut_slice()
            .iter_mut()
            .zip(source.fields.as_slice())
        {
            field.direct_element = old.direct_element;
        }
        for (record, old) in data
            .records
            .as_mut_slice()
            .iter_mut()
            .zip(source.records.as_slice())
        {
            record.optional = old.optional;
        }
        schema.set_tree_bindings(
            budget,
            (0..self.len()).map(|index| (self.tree_counter(index), self.tree_object(index))),
        )?;
        Ok(schema)
    }
    pub fn metadata_classes(&self) -> impl ExactSizeIterator<Item = MetadataClass<'_>> {
        self.data.class_evidence(self.data.dataset_classes)
    }
    /// Identity is scoped to this discovered schema, including its lifetime.
    /// Reopening even the same source creates a distinct checked identity.
    pub fn same_dataset(&self, other: &Schema) -> bool {
        Rc::ptr_eq(&self.data, &other.data)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn field_at(&self, index: usize) -> Option<FieldHandle> {
        (index < self.len()).then(|| FieldHandle {
            schema: self.clone(),
            index,
        })
    }
    #[inline]
    fn root_fields(&self) -> &[Field] {
        &self.data.fields.as_slice()[..self.len()]
    }

    pub(crate) fn same_field_names(&self, other: &Self) -> bool {
        self.len() == other.len()
            && self
                .root_fields()
                .iter()
                .zip(other.root_fields())
                .all(|(a, b)| self.data.field_name(a) == other.data.field_name(b))
    }

    /// Find a top-level field by exact name. Duplicate names are ambiguous.
    // Callers with literal names can specialize the length and byte comparisons.
    #[inline]
    pub fn field_named(&self, name: &[u8]) -> Result<Option<FieldHandle>, Error> {
        let mut selected = None;
        for (index, field) in self.root_fields().iter().enumerate() {
            if field.len == name.len() && self.data.field_name(field) == name {
                if selected.is_some() {
                    return Err(Error::new(
                        ErrorKind::InvalidRequest,
                        "ambiguous exact field name",
                        0,
                        0,
                    ));
                }
                selected = Some(index);
            }
        }
        Ok(selected.and_then(|index| self.field_at(index)))
    }
    pub(crate) fn owns(&self, field: &FieldHandle) -> bool {
        Rc::ptr_eq(&self.data, &field.schema.data)
    }
    pub(crate) fn has_budget(&self, budget: &MemoryBudget) -> bool {
        std::ptr::eq(self.data.names.budget().identity(), budget.identity())
    }
}

/// Opaque identity checked against its schema and selected batch field.
#[derive(Clone)]
pub struct FieldHandle {
    schema: Schema,
    pub(crate) index: usize,
}
impl FieldHandle {
    pub(crate) fn rntuple_record(&self) -> RNTupleRecord {
        self.schema.data.fields.as_slice()[self.index].rntuple_record
    }
    pub(crate) fn in_schema(schema: &Schema, index: usize) -> Self {
        debug_assert!(index < schema.field_count());
        Self {
            schema: schema.clone(),
            index,
        }
    }
    pub fn schema(&self) -> &Schema {
        &self.schema
    }
    pub fn name(&self) -> &[u8] {
        let data = &self.schema.data;
        data.field_name(&data.fields.as_slice()[self.index])
    }
    pub fn shape(&self) -> Option<Shape> {
        self.schema.data.fields.as_slice()[self.index].shape
    }
    /// Ordered outer-to-inner dimensions of a fixed array.
    pub fn dimensions(&self) -> Option<&[usize]> {
        matches!(self.shape(), Some(Shape::FixedArray(_)))
            .then(|| self.schema.dimensions_at(self.index))
    }
    /// Fixed dimensions inside a primitive sequence element, outermost first.
    pub fn inner_dimensions(&self) -> Option<&[usize]> {
        self.sequence_primitive()
            .map(|_| self.schema.dimensions_at(self.index))
    }
    /// Primitive stored by a sequence of scalars or fixed arrays.
    pub fn sequence_primitive(&self) -> Option<PrimitiveType> {
        self.schema.data.fields.as_slice()[self.index].primitive_element
    }
    /// The element shape of a fixed array or sequence.
    pub fn element_shape(&self) -> Option<Shape> {
        if let Some(Shape::FixedArray(kind)) = self.shape() {
            return Some(if self.schema.dimensions_at(self.index).len() == 1 {
                Shape::Primitive(kind)
            } else {
                Shape::FixedArray(kind)
            });
        }
        if let Some(kind) = self.sequence_primitive() {
            return Some(if self.schema.dimensions_at(self.index).is_empty() {
                Shape::Primitive(kind)
            } else {
                Shape::FixedArray(kind)
            });
        }
        if self.shape() == Some(Shape::Optional) {
            return self.children()?.next()?.shape();
        }
        if self.shape() != Some(Shape::Sequence) {
            return None;
        }
        if let Some(shape) = self.schema.data.fields.as_slice()[self.index].direct_element {
            return Some(shape);
        }
        self.schema.child(self.index).map(|node| {
            if self.schema.optional_node(node) {
                Shape::Optional
            } else {
                Shape::Record
            }
        })
    }
    pub fn metadata_classes(&self) -> impl ExactSizeIterator<Item = MetadataClass<'_>> {
        let field = self.schema.data.fields.as_slice()[self.index];
        self.schema.data.class_evidence(field.classes)
    }
    pub fn children(&self) -> Option<Fields> {
        self.schema
            .child(self.index)
            .map(|node| self.schema.fields_for(node))
    }
    pub(crate) fn same(&self, other: &Self) -> bool {
        self.index == other.index && self.schema.owns(other)
    }
}

pub(crate) fn array_elements(mut extents: impl Iterator<Item = usize>) -> Option<usize> {
    extents.try_fold(1usize, |count, len| {
        (len != 0)
            .then_some(len)
            .and_then(|len| count.checked_mul(len))
    })
}

fn dimension_overflow() -> Error {
    Error::codec(ErrorKind::ResourceLimit, "schema dimension capacity")
}

struct DimensionArena {
    values: BudgetArray<usize>,
    next: usize,
}

impl DimensionArena {
    fn new(budget: &MemoryBudget, count: usize) -> Result<Self, Error> {
        Ok(Self {
            values: BudgetArray::filled(budget, count, 0, 0)?,
            next: 0,
        })
    }

    fn append(&mut self, axes: impl Iterator<Item = usize>) -> Span {
        let start = self.next;
        for len in axes {
            self.values.as_mut_slice()[self.next] = len;
            self.next += 1;
        }
        Span {
            start,
            len: self.next - start,
        }
    }
}

impl SchemaData {
    #[inline]
    fn field_name(&self, field: &Field) -> &[u8] {
        &self.names.as_slice()[field.start..field.start + field.len]
    }

    fn dimensions(&self, span: Span) -> &[usize] {
        &self.dimensions.as_slice()[span.start..span.start + span.len]
    }
    fn class_evidence(
        &self,
        span: Span,
    ) -> impl Clone + ExactSizeIterator<Item = MetadataClass<'_>> {
        self.classes.as_slice()[span.start..span.start + span.len]
            .iter()
            .map(|class| MetadataClass {
                name: &self.names.as_slice()[class.name.start..class.name.start + class.name.len],
                version: class.version,
                checksum: class.checksum,
            })
    }
}
struct EvidenceArena {
    names: BudgetBuffer,
    classes: BudgetArray<ClassEvidence>,
    name_at: usize,
    class_at: usize,
}
impl EvidenceArena {
    fn name(&mut self, name: &[u8]) -> Span {
        let span = Span {
            start: self.name_at,
            len: name.len(),
        };
        self.names.as_mut_slice()[span.start..span.start + span.len].copy_from_slice(name);
        self.name_at += span.len;
        span
    }
    fn classes<'a>(&mut self, classes: impl Iterator<Item = MetadataClass<'a>>) -> Span {
        let start = self.class_at;
        for class in classes {
            let name = self.name(class.name);
            self.classes.as_mut_slice()[self.class_at] = ClassEvidence {
                name,
                version: class.version,
                checksum: class.checksum,
            };
            self.class_at += 1;
        }
        Span {
            start,
            len: self.class_at - start,
        }
    }
}

/// Fields of one record node; handles remain scoped to the owning schema.
#[derive(Clone)]
pub struct Fields {
    schema: Schema,
    span: Span,
    at: usize,
}
impl Iterator for Fields {
    type Item = FieldHandle;
    fn next(&mut self) -> Option<Self::Item> {
        if self.at == self.span.len {
            return None;
        }
        let field = FieldHandle {
            schema: self.schema.clone(),
            index: self.span.start + self.at,
        };
        self.at += 1;
        Some(field)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.span.len - self.at;
        (n, Some(n))
    }
}
impl ExactSizeIterator for Fields {}
