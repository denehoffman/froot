//! The admitted object-member subset of TBranchElement and TLeafElement.
pub(super) mod clones;
use super::*;
use crate::{MemoryBudget, MetadataClass, SourceCatalog, SourceClass};

pub(super) struct Inventory {
    storage: BudgetArray<Branch>,
    pub(super) resident: resident::Catalog,
    len: usize,
    budget: MemoryBudget,
    origin: u64,
}
impl Inventory {
    pub(super) fn new(
        budget: &MemoryBudget,
        len: usize,
        origin: u64,
        tree: Span,
        stored: Option<crate::compression::StoredExtent>,
    ) -> Result<Self, Error> {
        Ok(Self {
            resident: resident::Catalog::new(budget, origin, tree, stored)?,
            storage: BudgetArray::filled(budget, len, Branch::default(), origin)?,
            len,
            budget: budget.clone(),
            origin,
        })
    }
    pub(super) fn as_slice(&self) -> &[Branch] {
        &self.storage.as_slice()[..self.len]
    }
    pub(super) fn set(&mut self, index: usize, branch: Branch) {
        self.storage.as_mut_slice()[index] = branch;
    }
    pub(super) fn grow(&mut self, additional: usize) -> Result<Span, Error> {
        let start = self.len;
        let end = start.checked_add(additional).ok_or_else(|| {
            Error::new(
                ErrorKind::ResourceLimit,
                "TTree field inventory",
                self.origin,
                0,
            )
        })?;
        if end > self.storage.as_slice().len() {
            let capacity = end.max(start.saturating_mul(2));
            let mut new =
                BudgetArray::filled(&self.budget, capacity, Branch::default(), self.origin)?;
            new.as_mut_slice()[..start].copy_from_slice(self.as_slice());
            self.storage = new;
        }
        self.len = end;
        Ok(Span {
            start,
            len: additional,
        })
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Span {
    pub(super) start: usize,
    pub(super) len: usize,
}
impl Span {
    pub(super) fn of(value: &[u8], bytes: &[u8]) -> Self {
        Self {
            start: value.as_ptr() as usize - bytes.as_ptr() as usize,
            len: value.len(),
        }
    }
    pub(super) fn iter(self) -> Range<usize> {
        self.start..self.start + self.len
    }
    pub(super) fn name(self, bytes: &[u8]) -> &[u8] {
        &bytes[self.iter()]
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Leaf {
    name: Span,
    position: usize,
    count: Option<usize>,
    id: i32,
    kind: i32,
    len: usize,
    width: usize,
    scalar: bool,
    unsigned: bool,
}
#[derive(Clone, Copy, Default)]
pub(super) struct Element {
    pub(super) layout_version: u16,
    pub children: Span,
    pub leaf: Leaf,
    pub leaf_count: usize,
    pub offset_table: bool,
    pub branch_offset: u32,
    pub layout_ok: bool,
    pub(super) class: Span,
    parent: Span,
    clones_name: Span,
    position: usize,
    count: Option<usize>,
    has_second_count: bool,
    maximum: u32,
    version: u16,
    checksum: u32,
    id: i32,
    kind: i32,
    streamer_type: i32,
    qualified: Option<Qualified>,
    pub(super) vector: Option<crate::vector::VectorClass>,
    pub(super) text: Option<crate::StringEncoding>,
}
impl Element {
    fn ordinary(self) -> bool {
        self.layout_ok
            && self.branch_offset == 0
            && self.clones_name.len == 0
            && self.maximum == 0
            && self.count.is_none()
            && !self.has_second_count
    }
}
#[derive(Clone, Copy)]
struct Qualified {
    name: Option<&'static [u8]>,
    parent: Option<usize>,
    shape: Shape,
    declaring_class: Physics,
    value_class: Physics,
    clones_root: Option<usize>,
    clones_column: Option<&'static clones::ColumnSpec>,
}

fn pointer_position(wire: &mut Wire<'_>, map: &mut ObjectMap) -> Result<Option<usize>, Error> {
    let position = wire.at;
    Ok(match wire.pointer(map)? {
        Pointer::Null => None,
        Pointer::Reference(target) => Some(target),
        Pointer::Object { .. } => Some(position),
    })
}

pub(super) fn parse_leaf(
    body: &mut Wire<'_>,
    map: &mut ObjectMap,
    position: usize,
) -> Result<Leaf, Error> {
    let mut leaf = body.frame(1)?;
    let mut base = leaf.frame(2)?;
    let name = Span::of(base.named()?, body.bytes);
    let stored = base.u32()? as i32;
    let width = base.count()?;
    // An unsized split buffer can carry fLen=-1 and no primitive width.
    // Keep it in the inventory without advertising a scalar projection.
    let len = match stored {
        -1 if width == 0 => 0,
        n if n >= 0 => n as usize,
        _ => return Err(base.bad("negative split leaf length")),
    };
    let offset = base.u32()?;
    let range = base.u8()?;
    let unsigned = base.u8()?;
    if range > 1 || unsigned > 1 {
        return Err(base.bad("invalid split leaf boolean"));
    }
    let count = pointer_position(&mut base, map)?;
    base.finish()?;
    let id = leaf.u32()? as i32;
    let kind = leaf.u32()? as i32;
    leaf.finish()?;
    Ok(Leaf {
        name,
        position,
        count,
        id,
        kind,
        len,
        width,
        scalar: stored >= 0 && offset == 0 && range == 0,
        unsigned: unsigned != 0,
    })
}

pub(super) fn parse_element(
    layout_version: u16,
    wire: &mut Wire<'_>,
    map: &mut ObjectMap,
    branch: &mut Branch,
    position: usize,
) -> Result<(), Error> {
    let element = branch.element.as_mut().expect("split descriptor");
    element.class = Span::of(wire.string()?, wire.bytes);
    if layout_version == 1 {
        element.layout_version = layout_version;
        // This layout has no checksum or parent fields. Only the Geant4
        // primitive vectors below can supply the missing class identity.
        element.layout_ok &=
            crate::vector::VectorProfile::named(element.class.name(wire.bytes)).is_some();
        element.position = position;
        element.version = u16::try_from(wire.u32()?)
            .map_err(|_| wire.unsupported("wide TBranchElement class version"))?;
        element.id = wire.u32()? as i32;
        element.kind = wire.u32()? as i32;
        element.streamer_type = wire.u32()? as i32;
        return Ok(());
    }
    element.parent = Span::of(wire.string()?, wire.bytes);
    element.clones_name = Span::of(wire.string()?, wire.bytes);
    element.position = position;
    element.checksum = wire.u32()?;
    element.layout_version = layout_version;
    element.version = match layout_version {
        8 | 9 => u16::try_from(wire.u32()?)
            .map_err(|_| wire.unsupported("wide TBranchElement class version"))?,
        10 => wire.u16()?,
        _ => return Err(wire.unsupported("TBranchElement version")),
    };
    element.id = wire.u32()? as i32;
    element.kind = wire.u32()? as i32;
    element.streamer_type = wire.u32()? as i32;
    element.maximum = wire.u32()?;
    element.count = pointer_position(wire, map)?;
    element.has_second_count = pointer_position(wire, map)?.is_some();
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Physics {
    Lorentz,
    Vector,
    Object,
}
impl Physics {
    fn class(self) -> crate::physics::ClassVersion {
        match self {
            Self::Lorentz => crate::physics::LORENTZ_V4,
            Self::Vector => crate::physics::VECTOR3_V3,
            Self::Object => crate::physics::OBJECT_V1,
        }
    }
    fn name(self) -> &'static [u8] {
        self.class().name
    }
    fn evidence(self) -> MetadataClass<'static> {
        self.class().evidence()
    }
    fn source(self, catalog: &SourceCatalog) -> Option<SourceClass> {
        let expected = self.evidence();
        let source = catalog
            .resolve(expected.name, Some(expected.version))
            .ok()?;
        (source.checksum() == expected.checksum).then_some(source)
    }
}

#[derive(Clone, Copy)]
enum MemberValue {
    Base,
    Momentum,
    Bits,
    Scalar(PrimitiveType),
}
#[derive(Clone, Copy)]
struct Member {
    name: &'static [u8],
    code: i32,
    value: MemberValue,
}
fn member(class: Physics, id: i32) -> Option<Member> {
    let (name, code, value) = match (class, id) {
        (Physics::Lorentz | Physics::Vector, 0) => (b"TObject".as_slice(), 66, MemberValue::Base),
        (Physics::Lorentz, 1) => (b"fP".as_slice(), 61, MemberValue::Momentum),
        (Physics::Lorentz, 2) => (b"fE".as_slice(), 8, MemberValue::Scalar(PrimitiveType::F64)),
        (Physics::Vector, 1) => (b"fX".as_slice(), 8, MemberValue::Scalar(PrimitiveType::F64)),
        (Physics::Vector, 2) => (b"fY".as_slice(), 8, MemberValue::Scalar(PrimitiveType::F64)),
        (Physics::Vector, 3) => (b"fZ".as_slice(), 8, MemberValue::Scalar(PrimitiveType::F64)),
        (Physics::Object, 0) => (
            b"fUniqueID".as_slice(),
            13,
            MemberValue::Scalar(PrimitiveType::U32),
        ),
        (Physics::Object, 1) => (b"fBits".as_slice(), 15, MemberValue::Bits),
        _ => return None,
    };
    Some(Member { name, code, value })
}

fn catalog_agrees(member: Member, id: i32, source: &SourceClass) -> bool {
    if source.basis() == crate::SourceBasis::KnownBase {
        return true;
    }
    source.members().nth(id as usize).is_some_and(|entry| {
        entry.name == member.name
            && entry.type_code == member.code as u32
            && entry.array_dim == 0
            && entry.array_len == 0
            && entry.counter.is_none()
            && entry.stl.is_none()
            && match member.value {
                MemberValue::Base => {
                    entry.streamer_kind == b"TStreamerBase"
                        && entry.type_name == b"BASE"
                        && entry.base_version == Some(Physics::Object.class().version)
                        && entry.base_checksum == Physics::Object.evidence().checksum
                }
                MemberValue::Momentum => {
                    entry.streamer_kind == b"TStreamerObject"
                        && entry.type_name == Physics::Vector.class().name
                }
                MemberValue::Scalar(PrimitiveType::F64) => {
                    entry.streamer_kind == b"TStreamerBasicType"
                        && entry.type_name == b"double"
                        && entry.size == 8
                }
                _ => entry.streamer_kind == b"TStreamerBasicType" && entry.size == 4,
            }
    })
}

pub(super) fn qualify(inventory: &mut Inventory, roots: usize, bytes: &[u8]) -> Result<(), Error> {
    for index in 0..roots {
        let branch = inventory.as_slice()[index];
        let Some(element) = branch.element else {
            continue;
        };
        if let Some(vector) = crate::vector::VectorClass::named(element.class.name(bytes)) {
            let leaf = element.leaf;
            let vector = match (element.layout_version, vector) {
                (1, crate::vector::VectorClass::Primitive(kind))
                    if branch.branch_version == 8
                        && element.version == 0
                        && leaf.kind == 0
                        && leaf.len == 0 =>
                {
                    let Some(vector) = crate::vector::VectorProfile::for_kind(kind).geant4() else {
                        continue;
                    };
                    vector
                }
                (8..=10, vector)
                    if element.version == vector.evidence().version
                        && Some(element.checksum) == vector.evidence().checksum
                        && leaf.kind == -1
                        && leaf.len == 1 =>
                {
                    vector
                }
                _ => continue,
            };
            if element.ordinary()
                && element.offset_table
                && element.parent.len == 0
                && element.children.len == 0
                && element.leaf_count == 1
                && element.id == -1
                && element.kind == 0
                && element.streamer_type == -1
                && leaf.id == -1
                && leaf.width == 0
                && leaf.scalar
                && !leaf.unsigned
                && leaf.count.is_none()
                && leaf.name.name(bytes) == branch.physical_name(bytes)
            {
                let mut branch = branch;
                branch.element.as_mut().expect("vector branch").vector = Some(vector);
                branch.readable = true;
                inventory.set(index, branch);
            }
            continue;
        }
        if let Some(kind) = crate::StringEncoding::named(element.class.name(bytes)) {
            let evidence = kind.evidence();
            let leaf = element.leaf;
            if element.ordinary()
                && element.offset_table
                && element.parent.len == 0
                && element.children.len == 0
                && element.leaf_count == 1
                && element.version == evidence.version
                && Some(element.checksum) == evidence.checksum
                && element.id == -1
                && element.kind == -1
                && element.streamer_type == -1
                && leaf.id == -1
                && leaf.kind == -1
                && leaf.len == 1
                && leaf.width == 0
                && leaf.scalar
                && !leaf.unsigned
                && leaf.count.is_none()
                && leaf.name.name(bytes) == branch.physical_name(bytes)
            {
                let mut branch = branch;
                branch.element.as_mut().expect("string branch").text = Some(kind);
                branch.readable = true;
                inventory.set(index, branch);
            }
            continue;
        }
        if element.kind == 3 {
            clones::qualify(inventory, index, element, bytes)?;
            continue;
        }
        let class = match element.class.name(bytes) {
            b"TLorentzVector" => Physics::Lorentz,
            b"TVector3" => Physics::Vector,
            _ => continue,
        };
        let expected = class.evidence();
        if element.ordinary()
            && element.version == expected.version
            && Some(element.checksum) == expected.checksum
            && element.id == -2
            && element.kind == -1
            && element.streamer_type == -1
            && element.parent.len == 0
            && branch.basket_count() == 0
            && element.children.len > 0
            && element.leaf_count == 1
            && element.leaf.id == -2
        {
            mark(
                inventory,
                index,
                Qualified {
                    name: None,
                    parent: None,
                    shape: Shape::Record,
                    declaring_class: class,
                    value_class: class,
                    clones_root: None,
                    clones_column: None,
                },
            );
            qualify_children(inventory, index, element.children, class, bytes);
        }
    }
    Ok(())
}

fn mark(inventory: &mut Inventory, index: usize, qualified: Qualified) {
    let mut branch = inventory.as_slice()[index];
    branch.readable =
        qualified.clones_root.is_some() || matches!(qualified.shape, Shape::Primitive(_));
    branch
        .element
        .as_mut()
        .expect("qualified split branch")
        .qualified = Some(qualified);
    inventory.set(index, branch);
}

fn qualify_children(
    inventory: &mut Inventory,
    parent: usize,
    children: Span,
    class: Physics,
    bytes: &[u8],
) {
    let expected = class.evidence();
    for index in children.iter() {
        let branch = inventory.as_slice()[index];
        let Some(element) = branch.element else {
            continue;
        };
        if !element.ordinary()
            || element.class.name(bytes) != class.name()
            || element.parent.name(bytes) != class.name()
            || element.version != expected.version
            || Some(element.checksum) != expected.checksum
            || children.iter().any(|other| {
                other != index
                    && inventory.as_slice()[other]
                        .element
                        .is_some_and(|e| e.id == element.id)
            })
        {
            continue;
        }
        let Some(member) = member(class, element.id) else {
            continue;
        };
        if element.streamer_type != member.code {
            continue;
        }
        let (shape, value_class) = match member.value {
            MemberValue::Base | MemberValue::Momentum => {
                let (kind, child) = match member.value {
                    MemberValue::Base => (1, Physics::Object),
                    _ => (2, Physics::Vector),
                };
                if element.kind != kind
                    || element.children.len == 0
                    || element.leaf_count != 0
                    || branch.basket_count() != 0
                {
                    continue;
                }
                qualify_children(inventory, index, element.children, child, bytes);
                (Shape::Record, child)
            }
            MemberValue::Scalar(_) | MemberValue::Bits => {
                let primitive = match member.value {
                    MemberValue::Scalar(primitive) => primitive,
                    _ => PrimitiveType::U32,
                };
                let width = match member.value {
                    MemberValue::Bits => 0,
                    MemberValue::Scalar(PrimitiveType::F64) => 8,
                    _ => 4,
                };
                let leaf = element.leaf;
                if element.kind != 0
                    || element.children.len != 0
                    || element.leaf_count != 1
                    || leaf.id != element.id
                    || leaf.kind != member.code
                    || leaf.len != 1
                    || leaf.width != width
                    || !leaf.scalar
                    || leaf.count.is_some()
                    || leaf.name.name(bytes) != branch.physical_name(bytes)
                    || element.offset_table != matches!(member.value, MemberValue::Bits)
                {
                    continue;
                }
                (Shape::Primitive(primitive), class)
            }
        };
        mark(
            inventory,
            index,
            Qualified {
                name: Some(member.name),
                parent: Some(parent),
                shape,
                declaring_class: class,
                value_class,
                clones_root: None,
                clones_column: None,
            },
        );
    }
}

pub(super) fn validate_selection(
    inventory: &Inventory,
    mut index: usize,
    catalog: &SourceCatalog,
) -> Result<(), Error> {
    // Only the ancestry actually required by this projection participates in
    // binding. Branch discovery and ordinary scalar selection need no catalog.
    loop {
        let element = inventory.as_slice()[index]
            .element
            .expect("selected split branch");
        let binding = element.qualified.expect("qualified split ancestry");
        let source = binding.declaring_class.source(catalog).ok_or_else(|| {
            Error::new(
                ErrorKind::Unsupported,
                "split class version or checksum differs from catalog",
                inventory.origin,
                0,
            )
        })?;
        let Some(parent) = binding.parent else {
            return Ok(());
        };
        if !member(binding.declaring_class, element.id)
            .is_some_and(|member| catalog_agrees(member, element.id, &source))
        {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "split element ID differs from catalog",
                inventory.origin,
                0,
            ));
        }
        index = parent;
    }
}

pub(super) fn record_source(branch: Branch, catalog: &SourceCatalog) -> Option<SourceClass> {
    branch.element?.qualified?.value_class.source(catalog)
}

pub(super) fn is_split_record(branch: Branch) -> bool {
    branch
        .element
        .and_then(|element| element.qualified)
        .is_some_and(|field| field.shape == Shape::Record && field.clones_root.is_none())
}

impl Branch {
    pub(super) fn physical_name(self, bytes: &[u8]) -> &[u8] {
        &bytes[self.name_start..self.name_start + self.name_len]
    }
    pub(super) fn split_metadata(self) -> impl Iterator<Item = MetadataClass<'static>> + Clone {
        let qualified = self.element.and_then(|element| element.qualified);
        [
            qualified
                .filter(|q| q.shape == Shape::Sequence)
                .map(|_| MetadataClass {
                    name: b"TClonesArray",
                    version: 4,
                    checksum: Some(0xb6c0ca63),
                }),
            qualified.map(|q| q.declaring_class.evidence()),
            qualified
                .filter(|q| q.value_class != q.declaring_class)
                .map(|q| q.value_class.evidence()),
        ]
        .into_iter()
        .flatten()
    }
}

pub(super) fn schema(
    budget: &MemoryBudget,
    name: &[u8],
    bytes: &[u8],
    inventory: &Inventory,
    roots: usize,
    tree_classes: &[MetadataClass<'static>],
) -> Result<Schema, Error> {
    let branches = inventory.as_slice();
    Schema::build_graph(
        budget,
        name,
        tree_classes,
        branches.iter().enumerate().map(|(index, branch)| {
            let vector = branch.element.and_then(|element| element.vector);
            let text = branch.element.and_then(|element| element.text);
            let qualified = branch.element.and_then(|element| element.qualified);
            let shape = qualified
                .map(|q| q.shape)
                .or_else(|| {
                    (branch.counted.is_some() || vector.is_some()).then_some(Shape::Sequence)
                })
                .or_else(|| (text.is_some() || branch.cstring.is_some()).then_some(Shape::Bytes))
                .or_else(|| branch.fixed.map(|layout| layout.shape()))
                .or_else(|| {
                    branch
                        .primitive
                        .filter(|_| branch.readable && branch.element.is_none())
                        .map(Shape::Primitive)
                });
            let logical_name = qualified
                .and_then(|q| q.name)
                .unwrap_or_else(|| branch.physical_name(bytes));
            let child = branch
                .element
                .filter(|element| element.children.len != 0)
                .map(|_| index + 1)
                .or_else(|| {
                    branch
                        .fixed
                        .and_then(|layout| layout.members().map(|_| index + 1))
                });
            let virtual_record =
                qualified.is_some_and(|q| q.clones_root.is_some() && q.shape == Shape::Record);
            (
                logical_name,
                shape,
                branch
                    .metadata_classes()
                    .filter(move |_| !virtual_record)
                    .chain(branch.split_metadata())
                    .chain(vector.map(|profile| profile.evidence()))
                    .chain(text.map(|kind| kind.evidence())),
                child,
                super::fixed::dimensions(branch.fixed, bytes).chain(
                    branch
                        .counted
                        .into_iter()
                        .flat_map(move |leaf| leaf.axes(bytes)),
                ),
                branch
                    .counted
                    .map(|leaf| leaf.kind)
                    .or_else(|| vector.and_then(crate::vector::VectorClass::primitive)),
            )
        }),
        (0..branches.len() + 1).map(|node| {
            if node == 0 {
                (0, roots)
            } else {
                let branch = branches[node - 1];
                let span = branch
                    .fixed
                    .and_then(super::fixed::Layout::members)
                    .or_else(|| branch.element.map(|element| element.children))
                    .unwrap_or_default();
                (span.start, span.len)
            }
        }),
    )
}
