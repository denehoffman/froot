//! Dense clones with a count branch and flattened, counted member branches.
use super::*;
use crate::value::{RecordBuilder, RecordStorage};
use crate::{FieldType, RecordField, ScalarValue};

const MAX_MEMBERS: usize = 8;

#[derive(Clone, Copy)]
pub(super) struct ColumnSpec {
    path: &'static [&'static [u8]],
    suffix: &'static [u8],
    class: Physics,
    id: i32,
}
const FOUR_VECTOR: &[ColumnSpec] = &[
    ColumnSpec {
        path: &[b"TObject", b"fUniqueID"],
        suffix: b".fUniqueID",
        class: Physics::Object,
        id: 0,
    },
    ColumnSpec {
        path: &[b"TObject", b"fBits"],
        suffix: b".fBits",
        class: Physics::Object,
        id: 1,
    },
    ColumnSpec {
        path: &[b"fP", b"TObject", b"fUniqueID"],
        suffix: b".fP.fUniqueID",
        class: Physics::Object,
        id: 0,
    },
    ColumnSpec {
        path: &[b"fP", b"TObject", b"fBits"],
        suffix: b".fP.fBits",
        class: Physics::Object,
        id: 1,
    },
    ColumnSpec {
        path: &[b"fP", b"fX"],
        suffix: b".fP.fX",
        class: Physics::Vector,
        id: 1,
    },
    ColumnSpec {
        path: &[b"fP", b"fY"],
        suffix: b".fP.fY",
        class: Physics::Vector,
        id: 2,
    },
    ColumnSpec {
        path: &[b"fP", b"fZ"],
        suffix: b".fP.fZ",
        class: Physics::Vector,
        id: 3,
    },
    ColumnSpec {
        path: &[b"fE"],
        suffix: b".fE",
        class: Physics::Lorentz,
        id: 2,
    },
];
const THREE_VECTOR: &[ColumnSpec] = &[
    FOUR_VECTOR[0],
    FOUR_VECTOR[1],
    ColumnSpec {
        path: &[b"fX"],
        suffix: b".fX",
        class: Physics::Vector,
        id: 1,
    },
    ColumnSpec {
        path: &[b"fY"],
        suffix: b".fY",
        class: Physics::Vector,
        id: 2,
    },
    ColumnSpec {
        path: &[b"fZ"],
        suffix: b".fZ",
        class: Physics::Vector,
        id: 3,
    },
];

impl ColumnSpec {
    fn member(self) -> Member {
        member(self.class, self.id).expect("qualified physics member")
    }
    fn primitive(self) -> PrimitiveType {
        match self.member().value {
            MemberValue::Scalar(primitive) => primitive,
            MemberValue::Bits => PrimitiveType::U32,
            _ => unreachable!("qualified clones column"),
        }
    }
    fn width(self) -> usize {
        match self.primitive() {
            PrimitiveType::F64 => 8,
            _ => 4,
        }
    }
}

pub(in crate::ttree) fn qualify(
    inventory: &mut Inventory,
    root: usize,
    master: Element,
    bytes: &[u8],
) -> Result<(), Error> {
    let (class, specs) = match master.clones_name.name(bytes) {
        b"TLorentzVector" => (Physics::Lorentz, FOUR_VECTOR),
        b"TVector3" => (Physics::Vector, THREE_VECTOR),
        _ => return Ok(()),
    };
    let root_name = inventory.as_slice()[root].physical_name(bytes);
    let leaf = master.leaf;

    if !master.layout_ok
        || master.branch_offset != 0
        || !master.offset_table
        || master.class.name(bytes) != b"TClonesArray"
        || master.parent.len != 0
        || master.version != 4
        || master.checksum != 0xb6c0ca63
        || master.id != 0
        || master.streamer_type != -1
        || master.maximum > i32::MAX as u32
        || master.count.is_some()
        || master.has_second_count
        || master.children.len != specs.len()
        || master.leaf_count != 1
        || !leaf.scalar
        || leaf.unsigned
        || leaf.count.is_some()
        || leaf.id != 0
        || leaf.kind != -1
        || leaf.len != 1
        || leaf.width != 0
        || leaf.name.name(bytes).strip_prefix(root_name) != Some(b"_")
    {
        return Ok(());
    }
    let mut columns = [Branch::default(); MAX_MEMBERS];
    for (spec, column) in specs.iter().zip(&mut columns) {
        let mut candidates = inventory.as_slice()[master.children.iter()]
            .iter()
            .copied()
            .filter(|branch| {
                branch.physical_name(bytes).strip_prefix(root_name) == Some(spec.suffix)
            });
        let Some(branch) = candidates.next() else {
            return Ok(());
        };
        if candidates.next().is_some() || !qualifies_member(branch, *spec, master, class, bytes) {
            return Ok(());
        }
        *column = branch;
    }
    add_fields(
        inventory,
        root,
        root,
        class,
        0,
        specs,
        &columns[..specs.len()],
    )?;
    mark(
        inventory,
        root,
        Qualified {
            name: None,
            parent: None,
            shape: Shape::Sequence,
            declaring_class: class,
            value_class: class,
            clones_root: Some(root),
            clones_column: None,
        },
    );
    Ok(())
}

fn qualifies_member(
    branch: Branch,
    spec: ColumnSpec,
    master: Element,
    class: Physics,
    bytes: &[u8],
) -> bool {
    let Some(element) = branch.element else {
        return false;
    };
    let expected = spec.class.evidence();
    let leaf = element.leaf;
    let member = spec.member();
    // ROOT records the embedded momentum object's offset in this profile.
    // Basket payloads still start with the first slot's scalar value.
    let branch_offset = if spec.path[0] == b"fP" { 16 } else { 0 };
    let leaf_width = if matches!(member.value, MemberValue::Bits) {
        0
    } else {
        spec.width()
    };
    element.layout_ok
        && element.kind == 31
        && element.offset_table
        && element.children.len == 0
        && element.clones_name.len == 0
        && element.maximum == 0
        && element.branch_offset == branch_offset
        && element.count == Some(master.position)
        && !element.has_second_count
        && element.class.name(bytes) == expected.name
        && element.parent.name(bytes) == class.name()
        && element.version == expected.version
        && Some(element.checksum) == expected.checksum
        && element.id == spec.id
        && element.streamer_type == member.code
        && element.leaf_count == 1
        && leaf.scalar
        && leaf.count == Some(master.leaf.position)
        && leaf.id == spec.id
        && leaf.kind == member.code
        && leaf.len == 1
        && leaf.width == leaf_width
        && leaf.unsigned == matches!(member.value, MemberValue::Scalar(PrimitiveType::U32))
        && leaf.name.name(bytes) == branch.physical_name(bytes)
}

fn add_fields(
    inventory: &mut Inventory,
    root: usize,
    parent: usize,
    class: Physics,
    depth: usize,
    specs: &'static [ColumnSpec],
    columns: &[Branch],
) -> Result<(), Error> {
    let group_size = |specs: &[ColumnSpec]| {
        let name = specs[0].path[depth];
        specs
            .iter()
            .take_while(|spec| spec.path[depth] == name)
            .count()
    };
    let groups = specs
        .chunk_by(|left, right| left.path[depth] == right.path[depth])
        .count();
    let children = inventory.grow(groups)?;
    let mut branch = inventory.as_slice()[parent];
    branch.element.as_mut().expect("logical record").children = children;
    inventory.set(parent, branch);

    let mut start = 0;
    for index in children.iter() {
        let name = specs[start].path[depth];
        let length = group_size(&specs[start..]);
        let (branch, shape, declaring_class, value_class, column) =
            if depth + 1 == specs[start].path.len() {
                let spec = &specs[start];
                (
                    columns[start],
                    Shape::Primitive(spec.primitive()),
                    spec.class,
                    spec.class,
                    Some(spec),
                )
            } else {
                let (child, id) = if name == b"TObject" {
                    (Physics::Object, 0)
                } else {
                    (Physics::Vector, 1)
                };
                (
                    Branch {
                        element: Some(Element {
                            id,
                            ..Element::default()
                        }),
                        ..Branch::default()
                    },
                    Shape::Record,
                    class,
                    child,
                    None,
                )
            };
        inventory.set(index, branch);
        mark(
            inventory,
            index,
            Qualified {
                name: Some(name),
                parent: Some(parent),
                shape,
                declaring_class,
                value_class,
                clones_root: Some(root),
                clones_column: column,
            },
        );
        if column.is_none() {
            add_fields(
                inventory,
                root,
                index,
                value_class,
                depth + 1,
                &specs[start..start + length],
                &columns[start..start + length],
            )?;
        }
        start += length;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Binding {
    branch: usize,
    spec: &'static ColumnSpec,
}
pub(in crate::ttree) fn is_selected(inventory: &Inventory, index: usize) -> bool {
    inventory.as_slice()[index]
        .element
        .and_then(|element| element.qualified)
        .is_some_and(|binding| binding.clones_root.is_some())
}
#[derive(Clone)]
pub(in crate::ttree) struct Plan {
    master: usize,
    source: SourceClass,
    members: [Option<Binding>; MAX_MEMBERS],
}
impl Plan {
    pub(in crate::ttree) fn source(&self) -> &SourceClass {
        &self.source
    }
    pub(in crate::ttree) fn primary(&self, physical: usize, inventory: &Inventory) -> usize {
        if qualified(inventory, physical).clones_column.is_some() {
            physical
        } else {
            self.master
        }
    }
    pub(in crate::ttree) fn branches(&self) -> impl Iterator<Item = (usize, bool)> + '_ {
        std::iter::once((self.master, true)).chain(
            self.members
                .iter()
                .flatten()
                .map(|binding| (binding.branch, false)),
        )
    }

    pub(in crate::ttree) fn prepare<S: ByteSource>(
        tree: &TTree<'_, S>,
        field: &FieldHandle,
        catalog: &SourceCatalog,
    ) -> Result<(Self, FieldHandle), Error> {
        let mut plan = Self::for_field(&tree.metadata.branches, field, catalog)?;
        let budget = tree.file.memory_budget();
        let mut bound = 0;
        let mut projection = Projection {
            inventory: &tree.metadata.branches,
            selected: field.index,
            budget: &budget,
            members: &mut plan.members,
            next: &mut bound,
        };
        let element = projection.record(plan.master)?;
        plan.validate_members(tree, catalog)?;
        let schema = Schema::record(
            &budget,
            tree.name(),
            &[RecordField {
                name: field.name(),
                value: FieldType::Sequence(&element),
            }],
        )?;
        Ok((plan, schema.field_at(0).expect("one selected sequence")))
    }

    pub(in crate::ttree) fn prepare_selected<S: ByteSource>(
        tree: &TTree<'_, S>,
        field: &FieldHandle,
        selected: &[usize],
        catalog: &SourceCatalog,
    ) -> Result<Self, Error> {
        let mut plan = Self::for_field(&tree.metadata.branches, field, catalog)?;
        let mut members = plan.members.iter_mut();
        bind_selected(&tree.metadata.branches, plan.master, selected, &mut members);
        plan.validate_members(tree, catalog)?;
        Ok(plan)
    }

    fn for_field(
        inventory: &Inventory,
        field: &FieldHandle,
        catalog: &SourceCatalog,
    ) -> Result<Self, Error> {
        let binding = qualified(inventory, field.index);
        let master = binding.clones_root.expect("split clones projection");
        let source = qualified(inventory, master)
            .declaring_class
            .source(catalog)
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Unsupported,
                    "split clones class differs from catalog",
                    inventory.origin,
                    0,
                )
            })?;
        Ok(Self {
            master,
            source,
            members: [None; MAX_MEMBERS],
        })
    }

    fn validate_members<S: ByteSource>(
        &self,
        tree: &TTree<'_, S>,
        catalog: &SourceCatalog,
    ) -> Result<(), Error> {
        let budget = tree.file.memory_budget();
        let inventory = &tree.metadata.branches;
        for (branch, _) in self.branches() {
            validate_index(
                &tree.metadata,
                inventory.as_slice()[branch],
                tree.file.source_begin(),
                tree.file.source_end(),
                &budget,
            )?;
            validate_selection(inventory, branch, catalog)?;
        }
        Ok(())
    }

    pub(in crate::ttree) fn decode<S: ByteSource>(
        &self,
        reader: &BatchReader<'_, S>,
        count: usize,
        cache: &mut BasketCache,
    ) -> Result<EventBatch, Error> {
        let budget = reader.file.memory_budget();
        let charge = EventBatch::reserve_control(&budget)?;
        let offset_count = count.checked_add(1).ok_or_else(|| {
            Error::codec(ErrorKind::ResourceLimit, "split clones batch offset count")
        })?;
        let mut offsets =
            BudgetArray::filled(&budget, offset_count, 0usize, reader.metadata.key_offset)?;
        let maximum = reader.metadata.branches.as_slice()[self.master]
            .element
            .expect("count branch")
            .maximum;
        let stop = reader.next + count as u64;
        let range = reader.next..stop;
        visit_entries(
            reader,
            cache,
            self.master,
            range.clone(),
            BasketEntries::Offsets,
            |row, mut input| {
                let slots = input.u32()?;
                if slots > maximum {
                    return Err(input.bad("invalid split clones count"));
                }
                let offsets = offsets.as_mut_slice();
                offsets[row + 1] = offsets[row]
                    .checked_add(slots as usize)
                    .ok_or_else(|| input.bad("split clones slot extent overflow"))?;
                input.finish()
            },
        )
        .map_err(|error| self.annotate(reader, error))?;
        let offsets = offsets.as_slice();
        let slots = offsets[count];
        let width = self
            .members
            .iter()
            .flatten()
            .map(|column| column.spec.width())
            .sum::<usize>();
        let packed_bytes = slots.checked_mul(width).ok_or_else(|| {
            Error::codec(ErrorKind::ResourceLimit, "split clones projected columns")
        })?;
        let mut packed = budget.allocate_at(
            packed_bytes,
            "split clones projected columns",
            reader.metadata.key_offset,
        )?;
        let mut starts = [0; MAX_MEMBERS];
        let mut at = 0;
        for (index, binding) in self.members.iter().flatten().enumerate() {
            starts[index] = at;
            let width = binding.spec.width();
            visit_entries(
                reader,
                cache,
                binding.branch,
                range.clone(),
                BasketEntries::PossiblyEmpty,
                |row, mut input| {
                    let begin = at + offsets[row] * width;
                    let end = at + offsets[row + 1] * width;
                    if input.remaining() != end - begin {
                        return Err(input.bad("split clones member extent differs from count"));
                    }
                    if matches!(binding.spec.member().value, MemberValue::Bits) {
                        let mut status = input.clone();
                        for slot in 0..offsets[row + 1] - offsets[row] {
                            if status.u32()? & (1 << 4) != 0 {
                                let mut error =
                                    status.unsupported("persistent split TObject reference");
                                error.set_element_index(slot);
                                return Err(error);
                            }
                        }
                    }
                    packed.as_mut_slice()[begin..end].copy_from_slice(input.take(end - begin)?);
                    Ok(())
                },
            )
            .map_err(|error| self.annotate(reader, error))?;
            at += slots * width;
        }
        let mut storage = RecordStorage::new(&budget, reader.field.schema(), count)?;
        for row in 0..count {
            let mut actions = [const { None }; MAX_MEMBERS];
            for (index, binding) in self.members.iter().flatten().enumerate() {
                let at = starts[index];
                let width = binding.spec.width();
                let data =
                    &packed.as_slice()[at + offsets[row] * width..at + offsets[row + 1] * width];
                actions[index] = Some((binding.spec, Wire::new(data, 0)));
            }
            let mut record = RecordBuilder::for_row(reader.field.schema(), &mut storage, row);
            let mut sequence =
                record.sequence(reader.field.name(), offsets[row + 1] - offsets[row])?;
            sequence.source(&self.source)?;
            for slot in 0..sequence.len() {
                decode_slot(&mut sequence.element(slot)?, 0, &mut actions)?;
                sequence.validate_present_element(slot)?;
            }
            storage.validate_row(row)?;
        }
        crate::value::validate(&mut storage)?;
        Ok(EventBatch::records(
            reader.field.clone(),
            reader.physical.clone(),
            self.source.clone(),
            reader.next,
            count,
            storage,
            charge,
        ))
    }

    fn annotate<S: ByteSource>(&self, reader: &BatchReader<'_, S>, error: Error) -> Error {
        crate::decoder::annotate_transport(
            error,
            &self.source,
            Some(reader.metadata.key_offset),
            "split clones event",
            &reader.file.memory_budget(),
            crate::DecodeTransport::Split,
        )
    }
}

fn visit_entries<S: ByteSource>(
    reader: &BatchReader<'_, S>,
    cache: &mut BasketCache,
    index: usize,
    range: Range<u64>,
    layout: BasketEntries,
    mut visit: impl FnMut(usize, Wire<'_>) -> Result<(), Error>,
) -> Result<(), Error> {
    let branch = reader.metadata.branches.as_slice()[index];
    let mut visited = 0;
    for i in 0..branch.baskets {
        let start = indexed_u64(&reader.metadata, branch.basket_entries, i);
        let end = indexed_u64(&reader.metadata, branch.basket_entries, i + 1);
        if end <= range.start || start >= range.end {
            continue;
        }
        let basket = cache.load(reader.file, &reader.metadata, branch, i, layout)?;
        for entry in start.max(range.start)..end.min(range.end) {
            let bytes = basket
                .view
                .entry(basket.raw.as_slice(), (entry - start) as usize);
            visit((entry - range.start) as usize, basket.wire(bytes)).map_err(|mut error| {
                error.read_context = Some(crate::ReadContext {
                    dataset_key_offset: reader.metadata.key_offset,
                    field_index: Some(reader.physical.index),
                    entries: Some(entry..entry + 1),
                    accounting: reader.file.accounting(),
                });
                error
            })?;
            visited += 1;
        }
        cache.keep(branch, i, layout, basket);
    }
    if visited as u64 != range.end - range.start {
        return Err(Error::new(
            ErrorKind::Malformed,
            "incomplete split clones basket coverage",
            reader.metadata.key_offset,
            0,
        ));
    }
    Ok(())
}

fn qualified(inventory: &Inventory, index: usize) -> Qualified {
    inventory.as_slice()[index]
        .element
        .and_then(|element| element.qualified)
        .expect("qualified split field")
}

struct Projection<'a> {
    inventory: &'a Inventory,
    selected: usize,
    budget: &'a MemoryBudget,
    members: &'a mut [Option<Binding>; MAX_MEMBERS],
    next: &'a mut usize,
}
impl Projection<'_> {
    fn contains(&self, mut index: usize, ancestor: usize) -> bool {
        loop {
            if index == ancestor {
                return true;
            }
            let Some(parent) = qualified(self.inventory, index).parent else {
                return false;
            };
            index = parent;
        }
    }
    fn record(&mut self, index: usize) -> Result<Schema, Error> {
        let element = self.inventory.as_slice()[index]
            .element
            .expect("logical split record");
        let mut schemas: [Option<Schema>; MAX_MEMBERS] = std::array::from_fn(|_| None);
        let mut indices = [0; MAX_MEMBERS];
        let mut length = 0;
        for child in element.children.iter() {
            if !self.contains(child, self.selected) && !self.contains(self.selected, child) {
                continue;
            }
            if let Some(spec) = qualified(self.inventory, child).clones_column {
                self.members[*self.next] = Some(Binding {
                    branch: child,
                    spec,
                });
                *self.next += 1;
            } else {
                schemas[length] = Some(self.record(child)?);
            }
            indices[length] = child;
            length += 1;
        }
        let fields: [RecordField<'_>; MAX_MEMBERS] = std::array::from_fn(|i| {
            if i >= length {
                return RecordField {
                    name: b"",
                    value: FieldType::Primitive(PrimitiveType::I32),
                };
            }
            let binding = qualified(self.inventory, indices[i]);
            let value = match &schemas[i] {
                Some(schema) => FieldType::Record(schema),
                None => FieldType::Primitive(
                    binding
                        .clones_column
                        .expect("logical split scalar")
                        .primitive(),
                ),
            };
            RecordField {
                name: binding.name.expect("child logical field"),
                value,
            }
        });
        Schema::record(
            self.budget,
            qualified(self.inventory, index).value_class.name(),
            &fields[..length],
        )
    }
}

fn bind_selected(
    inventory: &Inventory,
    index: usize,
    selected: &[usize],
    members: &mut std::slice::IterMut<'_, Option<Binding>>,
) {
    let element = inventory.as_slice()[index]
        .element
        .expect("logical split record");
    for child in element
        .children
        .iter()
        .filter(|child| selected.binary_search(child).is_ok())
    {
        if let Some(spec) = qualified(inventory, child).clones_column {
            *members.next().expect("qualified split member count") = Some(Binding {
                branch: child,
                spec,
            });
        } else {
            bind_selected(inventory, child, selected, members);
        }
    }
}

type SlotAction<'a> = Option<(&'static ColumnSpec, Wire<'a>)>;

fn decode_slot(
    output: &mut RecordBuilder<'_>,
    depth: usize,
    actions: &mut [SlotAction<'_>],
) -> Result<(), Error> {
    let field = |action: &SlotAction<'_>| action.as_ref().map(|(spec, _)| spec.path[depth]);
    for group in actions.chunk_by_mut(|left, right| field(left) == field(right)) {
        let Some((spec, wire)) = &mut group[0] else {
            break;
        };
        let name = spec.path[depth];
        if depth + 1 != spec.path.len() {
            decode_slot(&mut output.record(name)?, depth + 1, group)?;
            continue;
        }
        let value = if spec.primitive() == PrimitiveType::F64 {
            ScalarValue::F64(f64::from_bits(wire.u64()?))
        } else {
            ScalarValue::U32(wire.u32()?)
        };
        output.set(name, value)?;
    }
    Ok(())
}
