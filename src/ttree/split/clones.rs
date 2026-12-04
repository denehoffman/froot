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
        let inventory = &tree.metadata.branches;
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
        let budget = tree.file.memory_budget();
        let mut members = [None; MAX_MEMBERS];
        let mut selected = 0;
        let mut projection = Projection {
            inventory,
            selected: field.index,
            budget: &budget,
            members: &mut members,
            next: &mut selected,
        };
        let element = projection.record(master)?;
        for branch in
            std::iter::once(master).chain(members.iter().flatten().map(|binding| binding.branch))
        {
            validate_index(
                &tree.metadata,
                inventory.as_slice()[branch],
                tree.file.source_begin(),
                tree.file.source_end(),
                &budget,
            )?;
            validate_selection(inventory, branch, catalog)?;
        }
        let schema = Schema::record(
            &budget,
            tree.name(),
            &[RecordField {
                name: field.name(),
                value: FieldType::Sequence(&element),
            }],
        )?;
        Ok((
            Self {
                master,
                source,
                members,
            },
            schema.field_at(0).expect("one selected sequence"),
        ))
    }

    pub(in crate::ttree) fn decode<S: ByteSource>(
        &self,
        reader: &BatchReader<'_, S>,
        count: usize,
    ) -> Result<EventBatch, Error> {
        let budget = reader.file.memory_budget();
        let charge = EventBatch::reserve_control(&budget)?;
        let mut storage = RecordStorage::new(&budget, reader.field.schema(), count)?;
        let mut counts = BasketCursor::default();
        let mut members: [BasketCursor; MAX_MEMBERS] =
            std::array::from_fn(|_| BasketCursor::default());
        let inventory = &reader.metadata.branches;
        let maximum = inventory.as_slice()[self.master]
            .element
            .expect("count branch")
            .maximum;
        for row in 0..count {
            let entry = reader.next + row as u64;
            let mut decode = || -> Result<(), Error> {
                let mut count = counts.entry(reader, self.master, entry, BasketEntries::Offsets)?;
                let slots = count.u32()?;
                if slots > maximum {
                    return Err(count.bad("invalid split clones count"));
                }
                count.finish()?;
                let slots = slots as usize;
                let mut actions = [const { None }; MAX_MEMBERS];
                for ((binding, cursor), action) in self
                    .members
                    .iter()
                    .flatten()
                    .zip(&mut members)
                    .zip(&mut actions)
                {
                    let wire = cursor.entry(
                        reader,
                        binding.branch,
                        entry,
                        BasketEntries::PossiblyEmpty,
                    )?;
                    if slots.checked_mul(binding.spec.width()) != Some(wire.remaining()) {
                        return Err(wire.bad("split clones member extent differs from count"));
                    }
                    *action = Some((binding.spec, wire));
                }
                let mut record = RecordBuilder::for_row(reader.field.schema(), &mut storage, row);
                let mut sequence = record.sequence(reader.field.name(), slots)?;
                sequence.source(&self.source)?;
                for slot in 0..slots {
                    let result = (|| {
                        let mut output = sequence.element(slot)?;
                        decode_slot(&mut output, 0, &mut actions)?;
                        sequence.validate_present_element(slot)
                    })();
                    result.map_err(|mut error| {
                        error.set_element_index(slot);
                        error
                    })?;
                }
                storage.validate_row(row)
            };
            decode().map_err(|mut error| {
                error.read_context = Some(crate::ReadContext {
                    dataset_key_offset: reader.metadata.key_offset,
                    field_index: Some(reader.physical.index),
                    entries: Some(entry..entry + 1),
                    accounting: budget.snapshot(),
                });
                crate::decoder::annotate_transport(
                    error,
                    &self.source,
                    Some(reader.metadata.key_offset),
                    "split clones event",
                    &budget,
                    crate::DecodeTransport::Split,
                )
            })?;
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
            let bits = wire.u32()?;
            if matches!(spec.member().value, MemberValue::Bits) && bits & (1 << 4) != 0 {
                return Err(wire.unsupported("persistent split TObject reference"));
            }
            ScalarValue::U32(bits)
        };
        output.set(name, value)?;
    }
    Ok(())
}

#[derive(Default)]
struct BasketCursor {
    next: usize,
    current: Option<LoadedBasket>,
}
struct LoadedBasket {
    raw: BudgetBuffer,
    offset: u64,
    start: u64,
    end: u64,
    view: BasketView,
}
impl BasketCursor {
    fn entry<'a, S: ByteSource>(
        &'a mut self,
        reader: &BatchReader<'_, S>,
        index: usize,
        entry: u64,
        layout: BasketEntries,
    ) -> Result<Wire<'a>, Error> {
        if self
            .current
            .as_ref()
            .is_none_or(|basket| basket.end <= entry)
        {
            self.current = None;
            let metadata = &reader.metadata;
            let branch = metadata.branches.as_slice()[index];
            while self.next < branch.baskets {
                let i = self.next;
                self.next += 1;
                let end = indexed_u64(metadata, branch.basket_entries, i + 1);
                if end <= entry {
                    continue;
                }
                let start = indexed_u64(metadata, branch.basket_entries, i);
                if start > entry {
                    break;
                }
                let offset = indexed_u64(metadata, branch.basket_seeks, i);
                let size = indexed_u32(metadata, branch.basket_bytes, i) as usize;
                let mut raw =
                    reader
                        .file
                        .memory_budget()
                        .allocate_at(size, "split clones basket", offset)?;
                reader
                    .file
                    .source()
                    .read_exact_at(offset, raw.as_mut_slice())
                    .map_err(|cause| {
                        Error::io("split clones basket fetch", offset, size as u64, cause)
                    })?;
                let bytes = metadata.bytes.as_slice();
                let view = BasketView::parse(
                    raw.as_slice(),
                    offset,
                    reader.file.source_begin(),
                    end - start,
                    branch.physical_name(bytes),
                    &bytes[metadata.tree_name_start
                        ..metadata.tree_name_start + metadata.tree_name_len],
                    layout,
                )?;
                self.current = Some(LoadedBasket {
                    raw,
                    offset,
                    start,
                    end,
                    view,
                });
                break;
            }
        }
        let basket = self.current.as_ref().ok_or_else(|| {
            Error::new(
                ErrorKind::Malformed,
                "missing split clones basket coverage",
                reader.metadata.key_offset,
                0,
            )
        })?;
        let raw = basket.raw.as_slice();
        let range = basket.view.entry(raw, (entry - basket.start) as usize);
        Ok(Wire::new(
            &raw[range.clone()],
            basket.offset + range.start as u64,
        ))
    }
}
