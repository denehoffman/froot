use crate::resources::BudgetArray;
use crate::{BudgetBuffer, Error, ErrorKind, MemoryBudget, Reservation};
use std::rc::Rc;

/// Logical shapes delivered by this slice. Discovery of other representations
/// is explicit through an unavailable shape; it never fabricates values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Primitive(PrimitiveType),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimitiveType {
    I32,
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
}
struct SchemaData {
    names: BudgetBuffer,
    fields: BudgetArray<Field>,
    dataset_name_len: usize,
    classes: BudgetArray<ClassEvidence>,
    dataset_classes: Span,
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
        let dataset_bytes = dataset_classes
            .iter()
            .try_fold(dataset_name.len(), |size, class| {
                size.checked_add(class.name.len())
            });
        let bytes = dataset_bytes
            .and_then(|size| {
                fields
                    .clone()
                    .try_fold(size, |size, (name, _, mut classes)| {
                        classes.try_fold(size.checked_add(name.len())?, |size, class| {
                            size.checked_add(class.name.len())
                        })
                    })
            })
            .ok_or_else(|| Error::new(ErrorKind::ResourceLimit, "schema name capacity", 0, 0))?;
        let class_count = fields
            .clone()
            .try_fold(dataset_classes.len(), |count, (_, _, classes)| {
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
            },
            0,
        )?;
        for (index, (name, shape, classes)) in fields.enumerate() {
            let span = arena.name(name);
            let classes = arena.classes(classes);
            descriptors.as_mut_slice()[index] = Field {
                start: span.start,
                len: name.len(),
                shape,
                classes,
            };
        }
        Ok(Self {
            data: Rc::new(SchemaData {
                names: arena.names,
                fields: descriptors,
                dataset_name_len: dataset_name.len(),
                classes: arena.classes,
                dataset_classes: dataset_class_span,
                _charge: charge,
            }),
        })
    }
    pub fn len(&self) -> usize {
        self.data.fields.as_slice().len()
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
    pub fn metadata_classes(&self) -> impl ExactSizeIterator<Item = MetadataClass<'_>> {
        let field = self.schema.data.fields.as_slice()[self.index];
        self.schema.data.class_evidence(field.classes)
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
