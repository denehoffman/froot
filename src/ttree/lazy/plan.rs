//! Logical output fields and the source coordinates needed to resolve them.
use super::*;
use crate::everyday::named_field;

#[derive(Clone, Copy)]
pub(super) enum Op {
    Field(usize),
    Entry,
    Index,
    At(usize),
    Lookup {
        values: usize,
        indices: usize,
        grouped: bool,
    },
}
#[derive(Clone)]
pub(super) struct Binding {
    field: FieldHandle,
    pub op: Op,
    class: Option<crate::SourceClass>,
}
impl Binding {
    fn plain(field: FieldHandle, op: Op) -> Self {
        Self {
            field,
            op,
            class: None,
        }
    }
}

pub(super) fn synthetic<S: ByteSource>(
    tree: &TTree<'_, S>,
    name: &[u8],
    ty: FieldType<'_>,
) -> Result<FieldHandle, Error> {
    let schema = Schema::record(
        &tree.file.memory_budget(),
        tree.name(),
        &[crate::RecordField { name, value: ty }],
    )?;
    Ok(schema.field_at(0).expect("one output field"))
}

pub(super) struct Plan<'a, S> {
    pub source: Rc<Source<'a, S>>,
    pub counter: Option<usize>,
    pub schema: Schema,
    // None is the identity view used by lazy_rows() on the original tree.
    pub bindings: Option<BudgetArray<Option<Binding>>>,
    _charge: Reservation,
}

impl<'a, S: ByteSource> Plan<'a, S> {
    fn bind(
        source: Rc<Source<'a, S>>,
        counter: Option<usize>,
        bindings: Option<BudgetArray<Option<Binding>>>,
    ) -> Result<TreeView<'a, S>, Error> {
        let tree = &source.tree;
        let budget = tree.file.memory_budget();
        let schema = if let Some(table) = &bindings {
            let slots = table.as_slice();
            let fields = slots
                .iter()
                .map(|slot| slot.as_ref().expect("bound output"));
            for (i, field) in fields.clone().enumerate() {
                let name = field.field.name();
                if name.is_empty() || fields.clone().take(i).any(|f| f.field.name() == name) {
                    return Err(invalid("empty or duplicate tree view field").with_field_name(name));
                }
            }
            let mut schema =
                Schema::projection(&budget, tree.name(), &[], fields.clone().map(|f| &f.field))?;
            schema.set_tree_bindings(
                &budget,
                fields.clone().map(|binding| {
                    if let Op::Field(source) = binding.op {
                        let counter = tree.schema().tree_counter(source).and_then(|index| {
                            fields
                                .clone()
                                .position(|f| matches!(f.op,Op::Field(i) if i==index))
                        });
                        (counter, tree.schema().tree_object(source))
                    } else {
                        (None, binding.class.as_ref().map(crate::SourceClass::name))
                    }
                }),
            )?;
            schema
        } else {
            tree.schema().clone()
        };
        let charge = budget.reserve((size_of::<Self>() + 2 * size_of::<usize>()) as u64)?;
        Ok(TreeView {
            plan: Rc::new(Self {
                source,
                counter,
                bindings,
                schema,
                _charge: charge,
            }),
        })
    }

    #[inline]
    pub fn field(&self, name: &[u8]) -> Result<FieldHandle, Error> {
        // bind rejects duplicates in explicit views. An identity view still
        // has the original schema and must report ambiguous stored names.
        if self.bindings.is_some() {
            self.schema
                .member_named(0, name)
                .ok_or_else(|| invalid("stored name not found in selection"))
        } else {
            named_field(&self.schema, name)
        }
    }

    pub fn op(&self, index: usize) -> Op {
        self.bindings.as_ref().map_or(Op::Field(index), |bindings| {
            bindings.as_slice()[index].as_ref().expect("bound field").op
        })
    }
}

impl<'a, S: ByteSource> TTree<'a, S> {
    /// Iterate original entries. Fetch each branch only when first requested.
    pub fn lazy_rows(&self) -> Result<LazyRows<'a, S>, Error> {
        Plan::bind(Source::new(self)?, None, None)?.lazy_rows()
    }

    /// One row per element of a counted array. Includes every branch whose
    /// stored leaf counter is this exact field, in tree order.
    pub fn group(&self, counter: impl AsRef<[u8]>) -> Result<TreeView<'a, S>, Error> {
        let field = named_field(self.schema(), counter.as_ref())?;
        let i = field.index;
        if !matches!(
            field.shape(),
            Some(Shape::Primitive(PrimitiveType::I32 | PrimitiveType::U32))
        ) {
            return Err(
                invalid("group counter must be an i32 or u32 scalar").with_field_name(field.name())
            );
        }
        let source = Source::new(self)?;
        let counted = self
            .schema()
            .fields()
            .filter(|f| self.schema().tree_counter(f.index) == Some(i));
        let mut bindings =
            BudgetArray::empty_slots(&self.file.memory_budget(), counted.clone().count())?;
        for (slot, f) in bindings.as_mut_slice().iter_mut().zip(counted) {
            *slot = Some(indexed(&source, f.index, f.name(), Op::At(f.index))?);
        }
        Plan::bind(source, Some(i), Some(bindings))
    }
}

fn indexed<S: ByteSource>(
    source: &Source<'_, S>,
    index: usize,
    name: &[u8],
    op: Op,
) -> Result<Binding, Error> {
    let (field, class) = source.element(index, name)?;
    Ok(Binding { field, op, class })
}

impl<'a, S: ByteSource> TreeSelection<'a, S> {
    fn view(&self) -> Result<TreeView<'a, S>, Error> {
        let tree = self.projection.tree();
        let source = Source::new(&tree)?;
        let mut bindings =
            BudgetArray::empty_slots(&tree.file.memory_budget(), self.schema().len())?;
        for (slot, read) in bindings
            .as_mut_slice()
            .iter_mut()
            .zip(self.projection.reads())
        {
            *slot = Some(Binding::plain(
                read.field().clone(),
                Op::Field(read.source_field().index),
            ));
        }
        Plan::bind(source, None, Some(bindings))
    }

    /// Read selected fields on demand, one row per source entry.
    pub fn lazy_rows(&self) -> Result<LazyRows<'a, S>, Error> {
        self.view()?.lazy_rows()
    }

    /// Include the original entry number in this projection.
    pub fn entry(&self, name: impl AsRef<[u8]>) -> Result<TreeView<'a, S>, Error> {
        self.view()?.entry(name)
    }

    /// Gather one element per event using a scalar index in the original tree.
    pub fn lookup(
        &self,
        values: impl AsRef<[u8]>,
        indices: impl AsRef<[u8]>,
    ) -> Result<TreeView<'a, S>, Error> {
        self.view()?.lookup(values, indices)
    }
    /// Gather one element per event under an explicit output name.
    pub fn lookup_as(
        &self,
        name: impl AsRef<[u8]>,
        values: impl AsRef<[u8]>,
        indices: impl AsRef<[u8]>,
    ) -> Result<TreeView<'a, S>, Error> {
        self.view()?.lookup_as(name, values, indices)
    }
}

/// A reusable virtual TTree. Its schema describes the output of the
/// transformations, including the class of each retrieved object.
pub struct TreeView<'a, S> {
    pub(super) plan: Rc<Plan<'a, S>>,
}

impl<'a, S: ByteSource> TreeView<'a, S> {
    /// The output schema, suitable for `PathWriter::create_tree`.
    pub fn schema(&self) -> &Schema {
        &self.plan.schema
    }

    fn add(
        &self,
        n: usize,
        items: impl Iterator<Item = Result<Binding, Error>>,
    ) -> Result<Self, Error> {
        let old = self
            .plan
            .bindings
            .as_ref()
            .expect("explicit view")
            .as_slice();
        let len = old
            .len()
            .checked_add(n)
            .ok_or_else(|| invalid("tree view capacity"))?;
        let mut next = BudgetArray::empty_slots(&self.plan.source.tree.file.memory_budget(), len)?;
        let (prefix, extra) = next.as_mut_slice().split_at_mut(old.len());
        prefix.clone_from_slice(old);
        let mut items = items;
        for slot in extra {
            *slot = Some(
                items
                    .next()
                    .ok_or_else(|| invalid("incorrect field count"))??,
            );
        }
        if items.next().is_some() {
            return Err(invalid("incorrect field count"));
        }
        Plan::bind(self.plan.source.clone(), self.plan.counter, Some(next))
    }

    /// Retain only these output fields. Counter and lookup dependencies
    /// remain available to the reader even when omitted here.
    pub fn select(
        &self,
        names: impl IntoIterator<IntoIter: ExactSizeIterator, Item: AsRef<[u8]>>,
    ) -> Result<Self, Error> {
        let names = names.into_iter();
        if names.len() == 0 {
            return Err(invalid("empty tree view projection"));
        }
        let mut next =
            BudgetArray::empty_slots(&self.plan.source.tree.file.memory_budget(), names.len())?;
        let old = self
            .plan
            .bindings
            .as_ref()
            .expect("explicit view")
            .as_slice();
        for (dest, name) in next.as_mut_slice().iter_mut().zip(names) {
            *dest = old[named_field(self.schema(), name.as_ref())?.index].clone();
        }
        if next.as_slice().iter().any(Option::is_none) {
            return Err(invalid("incorrect field count"));
        }
        Plan::bind(self.plan.source.clone(), self.plan.counter, Some(next))
    }

    /// Repeat event fields for every member of the group.
    pub fn repeat(&self, names: impl crate::MemberPath) -> Result<Self, Error> {
        let source = &self.plan.source;
        self.add(
            names.segments().count(),
            names.segments().map(|name| {
                let i = named_field(source.tree.schema(), name)?.index;
                Ok(Binding::plain(source.field(i)?, Op::Field(i)))
            }),
        )
    }

    /// Include the original, zero-based input entry number as a u64.
    pub fn entry(&self, name: impl AsRef<[u8]>) -> Result<Self, Error> {
        self.position(name.as_ref(), Op::Entry)
    }
    /// Include the zero-based position within the group as a u64.
    pub fn index(&self, name: impl AsRef<[u8]>) -> Result<Self, Error> {
        self.require_group()?;
        self.position(name.as_ref(), Op::Index)
    }
    fn position(&self, name: &[u8], op: Op) -> Result<Self, Error> {
        let field = synthetic(
            &self.plan.source.tree,
            name,
            FieldType::Primitive(PrimitiveType::U64),
        )?;
        self.add(1, std::iter::once(Ok(Binding::plain(field, op))))
    }
    fn require_group(&self) -> Result<usize, Error> {
        self.plan
            .counter
            .ok_or_else(|| invalid("field requires a group counter"))
    }

    /// Take the member at the group position in each named collection.
    pub fn at_index(&self, names: impl crate::MemberPath) -> Result<Self, Error> {
        let counter = self.require_group()?;
        let source = &self.plan.source;
        self.add(
            names.segments().count(),
            names.segments().map(|name| {
                let i = named_field(source.tree.schema(), name)?.index;
                if source
                    .tree
                    .schema()
                    .tree_counter(i)
                    .is_some_and(|c| c != counter)
                {
                    return Err(
                        invalid("array has a different group counter").with_field_name(name)
                    );
                }
                indexed(source, i, name, Op::At(i))
            }),
        )
    }

    /// Select an element by a stored index and use the collection's name.
    pub fn lookup(
        &self,
        values: impl AsRef<[u8]>,
        indices: impl AsRef<[u8]>,
    ) -> Result<Self, Error> {
        self.lookup_as(values.as_ref(), values.as_ref(), indices)
    }

    /// Gather a collection element. Source names resolve against the input
    /// tree. The index can be an event scalar or an array counted by this group.
    pub fn lookup_as(
        &self,
        name: impl AsRef<[u8]>,
        values: impl AsRef<[u8]>,
        indices: impl AsRef<[u8]>,
    ) -> Result<Self, Error> {
        let source = &self.plan.source;
        let schema = source.tree.schema();
        let v = named_field(schema, values.as_ref())?.index;
        let index = named_field(schema, indices.as_ref())?;
        let grouped = schema.tree_counter(index.index).is_some();
        let kind = if grouped
            && schema.tree_counter(index.index) == self.plan.counter
            && index.inner_dimensions().is_some_and(<[usize]>::is_empty)
        {
            index.sequence_primitive()
        } else if let Some(Shape::Primitive(kind)) = index.shape() {
            Some(kind)
        } else {
            None
        };
        if matches!(
            kind,
            None | Some(PrimitiveType::F32 | PrimitiveType::F64 | PrimitiveType::Bool)
        ) {
            return Err(invalid(
                "lookup requires an integer scalar or an index counted by this group",
            )
            .with_field_name(index.name()));
        }
        let op = Op::Lookup {
            values: v,
            indices: index.index,
            grouped,
        };
        self.add(1, std::iter::once(indexed(source, v, name.as_ref(), op)))
    }
}
