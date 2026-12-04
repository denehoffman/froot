use crate::resources::BudgetArray;
use crate::{BudgetBuffer, Error, ErrorKind, MemoryBudget, Reservation};
use std::rc::Rc;

/// Logical shapes delivered by this slice. Discovery of other representations
/// is explicit through an unavailable shape; it never fabricates values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Primitive(PrimitiveType),
    Record,
    Bytes,
    Sequence,
    Optional,
}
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
    Record(&'a Schema),
    Bytes,
    Sequence(&'a Schema),
    /// Sequence(Optional(Record)), preserving one indexed slot per source slot.
    SequenceOptional(&'a Schema),
}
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
    child: Option<usize>,
}
struct SchemaData {
    names: BudgetBuffer,
    fields: BudgetArray<Field>,
    dataset_name_len: usize,
    classes: BudgetArray<ClassEvidence>,
    dataset_classes: Span,
    records: BudgetArray<RecordNode>,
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
            fields.map(|(name, shape, evidence)| (name, shape, evidence, None)),
            std::iter::once((0, count)),
        )
    }
    pub(crate) fn build_graph<'a, 'c, I, C, R>(
        budget: &MemoryBudget,
        dataset_name: &[u8],
        dataset_classes: &[MetadataClass<'c>],
        fields: I,
        records: R,
    ) -> Result<Self, Error>
    where
        I: Iterator<Item = (&'a [u8], Option<Shape>, C, Option<usize>)> + Clone,
        C: Iterator<Item = MetadataClass<'c>> + Clone,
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
                    .try_fold(size, |size, (name, _, mut classes, _)| {
                        classes.try_fold(size.checked_add(name.len())?, |size, class| {
                            size.checked_add(class.name.len())
                        })
                    })
            })
            .ok_or_else(|| Error::new(ErrorKind::ResourceLimit, "schema name capacity", 0, 0))?;
        let class_count = fields
            .clone()
            .try_fold(dataset_classes.len(), |count, (_, _, classes, _)| {
                count.checked_add(classes.count())
            })
            .ok_or_else(|| Error::new(ErrorKind::ResourceLimit, "schema class capacity", 0, 0))?;
        let charge = budget.reserve(
            (std::mem::size_of::<SchemaData>() + 2 * std::mem::size_of::<usize>()) as u64,
        )?;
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
                child: None,
            },
            0,
        )?;
        for (index, (name, shape, classes, child)) in fields.enumerate() {
            let span = arena.name(name);
            let classes = arena.classes(classes);
            descriptors.as_mut_slice()[index] = Field {
                start: span.start,
                len: name.len(),
                shape,
                classes,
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
        for (i, field) in fields.iter().enumerate() {
            if fields[..i].iter().any(|other| other.name == field.name) {
                return Err(bad());
            }
            byte_count = byte_count.checked_add(field.name.len()).ok_or_else(bad)?;
            if let FieldType::Record(child)
            | FieldType::Sequence(child)
            | FieldType::SequenceOptional(child) = field.value
            {
                field_count = field_count
                    .checked_add(child.data.fields.as_slice().len())
                    .ok_or_else(bad)?;
                node_count = node_count
                    .checked_add(child.data.records.as_slice().len())
                    .ok_or_else(bad)?;
                byte_count = byte_count
                    .checked_add(child.data.names.len())
                    .ok_or_else(bad)?;
            }
        }
        let charge = budget.reserve(
            (std::mem::size_of::<SchemaData>() + 2 * std::mem::size_of::<usize>()) as u64,
        )?;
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
                child: None,
            };
            name_at += field.name.len();
            match field.value {
                FieldType::Primitive(p) => descriptor.shape = Some(Shape::Primitive(p)),
                FieldType::Bytes => descriptor.shape = Some(Shape::Bytes),
                FieldType::Record(child)
                | FieldType::Sequence(child)
                | FieldType::SequenceOptional(child) => {
                    descriptor.shape = Some(if matches!(field.value, FieldType::Record(_)) {
                        Shape::Record
                    } else {
                        Shape::Sequence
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
                dataset_name_len: name.len(),
                classes: BudgetArray::filled(budget, 0, ClassEvidence::default(), 0)?,
                dataset_classes: Span::default(),
                _charge: charge,
            }),
        })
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
        let overflow = || Error::codec(ErrorKind::ResourceLimit, "projection schema capacity");
        let mut names = name.len();
        let mut classes = dataset_classes.len();
        for class in dataset_classes {
            names = names.checked_add(class.name.len()).ok_or_else(overflow)?;
        }
        let roots = selected.clone().count();
        let mut field_count = roots;
        let mut node_count = 1usize;
        for field in selected.clone() {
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
            for part in std::iter::once(&old).chain(
                old.child
                    .into_iter()
                    .flat_map(|_| &source.fields.as_slice()[1..]),
            ) {
                names = names.checked_add(part.len).ok_or_else(overflow)?;
                for class in source.class_evidence(part.classes) {
                    names = names.checked_add(class.name.len()).ok_or_else(overflow)?;
                    classes = classes.checked_add(1).ok_or_else(overflow)?;
                }
            }
        }
        let charge = budget.reserve(
            (std::mem::size_of::<SchemaData>() + 2 * std::mem::size_of::<usize>()) as u64,
        )?;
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
                child: None,
            },
            0,
        )?;
        let mut records = BudgetArray::filled(budget, node_count, RecordNode::default(), 0)?;
        records.as_mut_slice()[0].fields.len = roots;
        let mut field_at = roots;
        let mut node_at = 1;
        for (output, field) in selected.enumerate() {
            let source = &field.schema.data;
            let old = source.fields.as_slice()[field.index];
            let mut copy = |entry: Field| {
                let span =
                    arena.name(&source.names.as_slice()[entry.start..entry.start + entry.len]);
                Field {
                    start: span.start,
                    len: span.len,
                    shape: entry.shape,
                    classes: arena.classes(source.class_evidence(entry.classes)),
                    child: entry.child.map(|node| node_at + node - 1),
                }
            };
            fields.as_mut_slice()[output] = copy(old);
            if old.child.is_some() {
                let field_delta = field_at - 1;
                for &entry in &source.fields.as_slice()[1..] {
                    fields.as_mut_slice()[field_at] = copy(entry);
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
                dataset_name_len: name.len(),
                dataset_classes,
                _charge: charge,
            }),
        })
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
                    _ => 0,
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
    pub(crate) fn child(&self, index: usize) -> Option<usize> {
        self.data.fields.as_slice()[index].child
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
    pub fn field_named(&self, name: &[u8]) -> Result<Option<FieldHandle>, Error> {
        let mut selected = None;
        for index in 0..self.len() {
            let field = self.field_at(index).expect("validated field index");
            if field.name() == name {
                if selected.is_some() {
                    return Err(Error::new(
                        ErrorKind::InvalidRequest,
                        "ambiguous exact field name",
                        0,
                        0,
                    ));
                }
                selected = Some(field);
            }
        }
        Ok(selected)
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
    pub fn schema(&self) -> &Schema {
        &self.schema
    }
    pub fn name(&self) -> &[u8] {
        let field = self.schema.data.fields.as_slice()[self.index];
        &self.schema.data.names.as_slice()[field.start..field.start + field.len]
    }
    pub fn shape(&self) -> Option<Shape> {
        self.schema.data.fields.as_slice()[self.index].shape
    }
    /// The qualified sequence element is a Record or Optional(Record).
    pub fn element_shape(&self) -> Option<Shape> {
        if self.shape() != Some(Shape::Sequence) {
            return None;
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

impl SchemaData {
    fn class_evidence(&self, span: Span) -> impl ExactSizeIterator<Item = MetadataClass<'_>> {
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
