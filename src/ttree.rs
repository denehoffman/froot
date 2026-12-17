mod baskets;
mod cache;
mod counted;
mod layout;
mod resident;
pub(crate) use layout::TreeClass;
use layout::{TreeClasses, metadata_class};
mod fixed;
mod members;
mod objects;
use baskets::ReadWindow;
use cache::BasketCache;
mod parallel;
mod projection;
pub use projection::{PreparedProjection, ProjectionBatches, ProjectionReader};
mod everyday;
pub(crate) mod lazy;
pub use everyday::{SelectedTreeBatch, TreeBatch, TreeBatches, TreeBranch, TreeSelection};
mod split;
mod strings;
mod user_info;
use crate::batch::fit_batch;
use crate::io::ByteSource;
use crate::leaf::LeafClass;
use crate::resources::BudgetArray;
use crate::wire::{ObjectMap, Pointer, Wire};
use crate::{
    BudgetBuffer, Error, ErrorKind, EventBatch, FieldHandle, KeyDescriptor, PrimitiveType,
    Reservation, RootFile, Schema, Shape,
};
use std::{ops::Range, rc::Rc};
mod physical;
pub use physical::BranchInfo;
pub(crate) use user_info::CollectionKind;
pub use user_info::{
    ObjectAvailability, UnavailableUserObject, UserInfo, UserInfoEntry, UserInfoStringElement,
    UserInfoStringList, UserInfoStringListMap, UserInfoStringListPair, UserInfoStringMap,
    UserInfoStringPair, UserInfoValue,
};

#[derive(Clone, Copy, Default)]
struct Branch {
    name_start: usize,
    name_len: usize,
    title: split::Span,
    physical_children: split::Span,
    stored_entries: u64,
    leaf_count: usize,
    basket_bytes: usize,
    basket_entries: layout::Index,
    basket_seeks: layout::Index,
    baskets: usize,
    resident: resident::Span,
    leaf_offsets: bool,
    capacity: usize,
    readable: bool,
    leaf_classes: u16,
    branch_version: u16,
    fill_version: u16,
    io_version: Option<u16>,
    primitive: Option<PrimitiveType>,
    object: bool,
    class_start: usize,
    class_len: usize,
    element: Option<split::Element>,
    fixed: Option<fixed::Layout>,
    counted: Option<counted::CountedLeaf>,
    counter: Option<counted::CounterLeaf>,
    cstring: Option<usize>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum BranchLayout {
    Ordinary,
    Object,
    Element,
}

const LEAF_OBJECT: u16 = 1 << 13;
const LEAF_ELEMENT: u16 = 1 << 14;
const LEAF_C: u16 = 1 << 15;

struct Metadata {
    bytes: BudgetBuffer,
    branches: split::Inventory,
    schema: Schema,
    entries: u64,
    versions: layout::Versions,
    tree_name_start: usize,
    tree_name_len: usize,
    key_offset: u64,
    user_info: Option<user_info::Location>,
    index: Option<IndexLocation>,
    _charge: Reservation,
}

struct IndexLocation {
    bytes: split::Span,
    origin: u64,
    stored: Option<crate::compression::StoredExtent>,
}

/// Explicit TTree owner with a checked logical schema and private basket index.
pub struct TTree<'a, S> {
    file: &'a RootFile<S>,
    metadata: Rc<Metadata>,
}
struct FieldPreparation {
    catalog: Option<crate::SourceCatalog>,
    reserve_control: bool,
}
impl FieldPreparation {
    fn catalog<S: ByteSource>(
        &mut self,
        file: &RootFile<S>,
    ) -> Result<&crate::SourceCatalog, Error> {
        if self.catalog.is_none() {
            self.catalog = Some(file.source_catalog()?);
        }
        Ok(self.catalog.as_ref().expect("loaded source catalog"))
    }
}
impl<S: ByteSource> RootFile<S> {
    pub fn open_tree(&self, key: &KeyDescriptor<'_>) -> Result<TTree<'_, S>, Error> {
        self.root_directory().open_tree(key)
    }

    pub(crate) fn open_tree_in(
        &self,
        directory_offset: u64,
        key: &KeyDescriptor<'_>,
    ) -> Result<TTree<'_, S>, Error> {
        let class = TreeClass::named(key.class_name());
        let bytes = self.payload_in(key, class.name(), directory_offset)?;
        let tree = self
            .interpret_tree(key, bytes)
            .map_err(|error| key.attribute_payload_error(error))?;
        self.check_cancelled("opening TTree", key.offset())?;
        Ok(tree)
    }
    fn interpret_tree(
        &self,
        key: &KeyDescriptor<'_>,
        bytes: BudgetBuffer,
    ) -> Result<TTree<'_, S>, Error> {
        let budget = self.memory_budget();
        let charge = budget.reserve_at(
            (std::mem::size_of::<Metadata>() + 2 * std::mem::size_of::<usize>()) as u64,
            "tree metadata control",
            key.offset(),
        )?;
        let origin = key.offset() + key.key_bytes() as u64;
        let mut map = ObjectMap {
            marks: budget.allocate_at(bytes.len(), "metadata object tags", origin)?,
            base: key.key_bytes() as usize,
        };
        let mut outer = Wire::new(bytes.as_slice(), origin);
        let class = TreeClass::named(key.class_name());
        let mut tuple = class
            .tuple()
            .map(|(wrapper, _)| outer.frame(wrapper.version as u16))
            .transpose()?;
        let (tree_version, mut tree) = tuple.as_mut().unwrap_or(&mut outer).frame_any()?;
        let name = tree.named()?;
        let tree_name_start = name.as_ptr() as usize - bytes.as_slice().as_ptr() as usize;
        let tree_name_len = name.len();
        let line = layout::attribute(&mut tree, 6)?;
        let fill = layout::attribute(&mut tree, 4)?;
        let (marker_version, mut marker) = tree.frame_any()?;
        if !matches!(marker_version, 1..=3) {
            return Err(marker.unsupported("TAttMarker version in TTree"));
        }
        marker.take(8)?;
        marker.finish()?;
        let header = layout::TreeHeader::read(tree_version, &mut tree)?;
        let entries = header.entries;
        let versions = layout::Versions {
            class,
            tree: tree_version,
            line,
            fill,
            marker: marker_version,
            io: header.io,
        };
        let (mut branch_array, count) = tree.array()?;
        let mut branches = split::Inventory::new(
            &budget,
            count,
            origin,
            split::Span::of(name, bytes.as_slice()),
            key.compressed_extent(),
        )?;
        for index in 0..count {
            let branch = parse_node(
                &mut branch_array,
                &mut map,
                entries,
                &mut branches,
                0,
                index,
            )?;
            branches.set(index, branch);
        }
        branch_array.finish()?;
        // The top-level leaf array is an alias inventory; selected leaf schemas
        // were read from their owning branches. It must contain valid references.
        let (mut leaves, n) = tree.array()?;
        for _ in 0..n {
            match leaves.pointer(&mut map)? {
                Pointer::Reference(_) | Pointer::Null => {}
                Pointer::Object { .. } => {
                    return Err(leaves.unsupported("nonalias tree leaf inventory"));
                }
            }
        }
        leaves.finish()?;
        let (index, user_info) = header.tail.read(&mut tree, map, key.compressed_extent())?;
        tree.finish()?;
        if let Some(mut tuple) = tuple {
            if tuple.count()? != count {
                return Err(tuple.bad("TNtuple variable count differs from branch count"));
            }
            tuple.finish()?;
        }
        outer.finish()?;
        counted::qualify(&mut branches, count, bytes.as_slice());
        let mut schema = if branches.as_slice().iter().any(|branch| {
            branch.element.is_some()
                || branch.fixed.is_some()
                || branch.counted.is_some()
                || branch.cstring.is_some()
        }) {
            split::qualify(&mut branches, count, bytes.as_slice())?;
            split::schema(
                &budget,
                name,
                bytes.as_slice(),
                &branches,
                count,
                TreeClasses::new(versions).as_slice(),
            )?
        } else {
            Schema::build(
                &budget,
                name,
                TreeClasses::new(versions).as_slice(),
                branches.as_slice().iter().take(count).map(|branch| {
                    (
                        branch.physical_name(bytes.as_slice()),
                        branch
                            .primitive
                            .filter(|_| branch.readable)
                            .map(Shape::Primitive),
                        branch.metadata_classes(),
                    )
                }),
            )?
        };
        schema.set_tree_bindings(
            &budget,
            branches.as_slice()[..count].iter().map(|branch| {
                let class = (branch.readable && branch.object).then(|| {
                    &bytes.as_slice()[branch.class_start..branch.class_start + branch.class_len]
                });
                (branch.counted.and_then(|leaf| leaf.counter_index), class)
            }),
        )?;
        Ok(TTree {
            file: self,
            metadata: Rc::new(Metadata {
                bytes,
                branches,
                schema,
                entries,
                versions,
                tree_name_start,
                tree_name_len,
                key_offset: key.offset(),
                user_info,
                index,
                _charge: charge,
            }),
        })
    }
}

fn parse_node(
    list: &mut Wire<'_>,
    map: &mut ObjectMap,
    entries: u64,
    branches: &mut split::Inventory,
    depth: usize,
    index: usize,
) -> Result<Branch, Error> {
    let position = list.at;
    let Pointer::Object { class, mut body } = list.pointer(map)? else {
        return Err(list.unsupported("null or referenced branch"));
    };
    let branch = match class {
        b"TBranch" if depth == 0 => parse_branch(
            &mut body,
            map,
            entries,
            BranchLayout::Ordinary,
            branches,
            depth,
            index,
        )?,
        b"TBranchObject" if depth == 0 => {
            let mut object = body.frame(1)?;
            let branch = parse_branch(
                &mut object,
                map,
                entries,
                BranchLayout::Object,
                branches,
                depth,
                index,
            )?;
            if object.string()?
                != &body.bytes[branch.class_start..branch.class_start + branch.class_len]
            {
                return Err(object.bad("branch and leaf object classes differ"));
            }
            object.finish()?;
            branch
        }
        b"TBranchElement" => {
            let (version, mut element) = body.frame_any()?;
            let mut branch = parse_branch(
                &mut element,
                map,
                entries,
                BranchLayout::Element,
                branches,
                depth,
                index,
            )?;
            split::parse_element(version, &mut element, map, &mut branch, position)?;
            element.finish()?;
            branch
        }
        _ => return Err(body.unsupported("TTree branch class")),
    };
    body.finish()?;
    Ok(branch)
}

fn parse_branch(
    body: &mut Wire<'_>,
    map: &mut ObjectMap,
    entries: u64,
    layout: BranchLayout,
    branches: &mut split::Inventory,
    depth: usize,
    index: usize,
) -> Result<Branch, Error> {
    let object = layout == BranchLayout::Object;
    let mut element = (layout == BranchLayout::Element).then(split::Element::default);
    let (branch_version, mut b) = body.frame_any()?;
    let header = layout::BranchLayout::select(branch_version, &b)?;
    let (name, title) = b.named_with_title()?;
    let branch_title = title;
    let name_start = name.as_ptr() as usize - b.bytes.as_ptr() as usize;
    let fill_version = layout::attribute(&mut b, 4)?;
    b.u32()?; // Configured compression preference. Each basket carries its actual transport.
    b.count()?;
    let offset_len = b.count()?;
    let baskets = b.count()?;
    let entry_number = if header.legacy_counts {
        b.count()? as u64
    } else {
        b.entries()?
    };
    let (io_version, features) = if header.features {
        let (version, features) = b.io_features()?;
        (Some(version), features)
    } else {
        (None, true)
    };
    let offset = b.u32()?;
    let capacity = b.count()?;
    let split = b.u32()?;
    let branch_entries = layout::entry_count(&mut b, header.legacy_counts)?;
    let first = if header.first_entry { b.entries()? } else { 0 };
    b.take(16)?;
    let (mut children, child_count) = b.array()?;
    let mut physical_children = split::Span::default();
    if let Some(element) = &mut element {
        if depth >= 64 && child_count != 0 {
            return Err(children.unsupported("split branch hierarchy too deep"));
        }
        element.children = branches.grow(child_count)?;
        physical_children = element.children;
        for index in element.children.iter() {
            let child = parse_node(&mut children, map, entries, branches, depth + 1, index)?;
            branches.set(index, child);
        }
    } else {
        for _ in 0..child_count {
            match children.pointer(map)? {
                Pointer::Null | Pointer::Reference(_) => {}
                Pointer::Object { .. } => return Err(children.unsupported("nested branch layout")),
            }
        }
    }
    children.finish()?;
    let (mut leaves, n) = b.array()?;
    let ordinary = layout == BranchLayout::Ordinary;
    let mut members = if ordinary && n > 1 {
        branches.grow(n)?
    } else {
        split::Span::default()
    };
    let mut fixed_width = (ordinary && n > 0).then_some(0usize);
    let mut single = None;
    let mut counted = None;
    let mut counter = None;
    let mut cstring = None;
    let mut scalar = n == 1;
    let mut leaf_classes = 0;
    let mut primitive = None;
    let mut class_start = 0;
    let mut class_len = 0;
    for i in 0..n {
        let mut position = leaves.at;
        let mut pointer = leaves.pointer(map)?;
        if let Pointer::Reference(target) = pointer
            && element.is_some()
        {
            // ROOT can define the count leaf in a child before listing it in
            // the parent branch's own leaf array.
            position = target;
            let mut leaf = Wire::new(leaves.bytes, leaves.origin());
            leaf.at = position;
            pointer = leaf.pointer(map)?;
        }
        let Pointer::Object { class, mut body } = pointer else {
            return Err(leaves.unsupported("nonowned branch leaf"));
        };
        if let Some(element) = &mut element {
            if class != b"TLeafElement" {
                return Err(body.unsupported("split leaf class"));
            }
            leaf_classes |= LEAF_ELEMENT;
            element.leaf = split::parse_leaf(&mut body, map, position)?;
            body.finish()?;
            continue;
        }
        let (leaf_version, mut leaf) = body.frame_any()?;
        let leaf_class = LeafClass::from_name(class)
            .map(|class| {
                class
                    .with_version(leaf_version)
                    .ok_or_else(|| leaf.unsupported("primitive leaf version"))
            })
            .transpose()?;
        let encoding = leaf_class.map_or(crate::leaf::Encoding::Native, LeafClass::encoding);
        let object_leaf = object && class == b"TLeafObject";
        let char_leaf = ordinary && class == b"TLeafC";
        leaf_classes |= match leaf_class {
            Some(class) => class.mask(),
            None if object_leaf => LEAF_OBJECT,
            None if char_leaf => LEAF_C,
            None => return Err(body.unsupported("primitive leaf class")),
        };
        if leaf_class.is_none() && leaf_version != if object_leaf { 4 } else { 1 } {
            return Err(leaf.unsupported("leaf version"));
        }
        let mut base = leaf.frame(2)?;
        let mut named = base.frame(1)?;
        named.tobject()?;
        let leaf_name = named.string()?;
        let title = named.string()?;
        named.finish()?;
        if class == b"TLeafObject" {
            class_start = title.as_ptr() as usize - body.bytes.as_ptr() as usize;
            class_len = title.len();
        }
        let len = base.count()?;
        let width = base.count()?;
        let offset = base.u32()?;
        let is_range = base.u8()?;
        let unsigned = base.u8()?;
        if is_range > 1 || unsigned > 1 {
            return Err(base.bad("invalid leaf boolean"));
        }
        let count = base.pointer(map)?;
        primitive = leaf_class.and_then(|class| class.primitive(unsigned != 0));
        // A range annotation changes the encoding. Keep the owning tree
        // inspectable without interpreting that leaf as a default float.
        if encoding != crate::leaf::Encoding::Native
            && (title.contains(&b',') || branch_title.contains(&b','))
        {
            primitive = None;
        }
        if ordinary
            && n == 1
            && offset == 0
            && leaf_name == name
            && let Some(kind) = primitive.filter(|kind| kind.width() == width)
            && let Pointer::Reference(target) = count
        {
            counted = counted::CountedLeaf::parse(
                leaf_name, title, body.bytes, kind, len, target, encoding,
            );
        }
        if let Some(at) = fixed_width {
            let candidate = primitive
                .filter(|kind| {
                    kind.width() == width && offset as usize == at && matches!(count, Pointer::Null)
                })
                .and_then(|kind| {
                    fixed::Leaf::parse(leaf_name, title, body.bytes, kind, len, at, encoding)
                });
            fixed_width = candidate.and_then(|leaf| {
                at.checked_add(leaf.bytes)
                    .filter(|bytes| *bytes <= i32::MAX as usize)
            });
            if let Some(leaf) = candidate.filter(|_| fixed_width.is_some()) {
                if n == 1 {
                    single = Some((leaf_name, leaf, leaf_classes));
                } else {
                    branches.set(
                        members.start + i,
                        fixed::member(
                            body.bytes,
                            leaf_name,
                            leaf,
                            leaf_class.unwrap().mask(),
                            index,
                        ),
                    );
                }
            }
        }
        scalar &= (object_leaf && unsigned == 0
            || !object
                && primitive.is_some()
                && leaf_class.is_some_and(|class| class.width() == width))
            && len == 1
            && offset == 0
            && matches!(count, Pointer::Null)
            && (object_leaf || !title.contains(&b'['));
        base.finish()?;
        if object_leaf {
            let virtual_class = leaf.u8()?;
            if virtual_class > 1 {
                return Err(leaf.bad("invalid virtual object leaf flag"));
            }
            scalar &= virtual_class == 1;
        } else if char_leaf {
            let minimum = leaf.u32()?;
            let maximum = leaf.u32()? as i32;
            if n == 1
                && leaf_name == name
                && title == leaf_name
                && matches!(count, Pointer::Null)
                && offset == 0
                && width == 1
                && is_range == 0
                && unsigned == 0
                && minimum == 0
                && maximum >= 0
                && maximum as usize <= len
                && len != 0
            {
                cstring = Some(if maximum == 0 { len } else { maximum as usize });
            }
        } else {
            if ordinary
                && n == 1
                && scalar
                && is_range == 1
                && matches!(primitive, Some(PrimitiveType::I32 | PrimitiveType::U32))
            {
                leaf.u32()?; // Stored minimum.
                let maximum = leaf.u32()?;
                if primitive == Some(PrimitiveType::U32) || maximum <= i32::MAX as u32 {
                    counter = Some(counted::CounterLeaf {
                        position,
                        name: split::Span::of(leaf_name, body.bytes),
                        maximum,
                    });
                }
            } else {
                leaf.take(2 * encoding.width(leaf_class.expect("ordinary scalar leaf").width()))?;
            }
        }
        leaf.finish()?;
        body.finish()?;
    }
    leaves.finish()?;
    let resident_array = b.array()?;
    let basket_bytes = b.numeric_array(capacity, 4)?;
    let (basket_entries, basket_seeks) = header.index(&mut b, capacity)?;
    let local = b.string()?.is_empty();
    b.finish()?;
    let coordinates = branch_entries == entries && first == 0;
    if baskets >= capacity {
        return Err(body.bad("missing terminal basket entry slot"));
    }
    let (resident, supported) =
        branches
            .resident
            .parse(resident_array, map, name, capacity, basket_entries)?;
    // For a detached tree, fWriteBasket counts completed in-memory
    // baskets as well. Only the prefix before the first resident slot
    // has external records to fetch.
    let baskets = branches.resident.external_count(resident, baskets, body)?;
    if supported && element.is_none() && branch_entries != 0 && baskets == 0 && resident.is_empty()
    {
        return Err(body.bad("missing terminal basket entry slot"));
    }
    if let Some(element) = &mut element {
        element.leaf_count = n;
        element.offset_table = offset_len != 0;
        element.branch_offset = offset;
        element.layout_ok = features
            && local
            && supported
            && coordinates
            && (entry_number == entries || (baskets == 0 && entry_number == 0));
    }
    let common = element.is_none()
        && coordinates
        && entry_number == entries
        && features
        && offset == 0
        && split == 0
        && child_count == 0
        && local
        && supported;
    let mut fixed = None;
    if let Some(bytes) = fixed_width.filter(|_| common && offset_len == 0) {
        if let Some((leaf_name, leaf, classes)) = single {
            if leaf_name != name {
                members = branches.grow(1)?;
                branches.set(
                    members.start,
                    fixed::member(body.bytes, leaf_name, leaf, classes, index),
                );
                fixed = Some(fixed::Layout::Record { members, bytes });
            } else if leaf.is_array() {
                fixed = Some(fixed::Layout::Leaf {
                    source: index,
                    leaf,
                });
            }
        }
        if n > 1 && fixed::distinct_names(branches.as_slice(), members, body.bytes) {
            fixed = Some(fixed::Layout::Record { members, bytes });
        }
    }
    if fixed.is_none() {
        for member in members.iter() {
            branches.set(member, Branch::default());
        }
    }
    let cstring = cstring.filter(|_| common && offset_len != 0);
    Ok(Branch {
        name_start,
        name_len: name.len(),
        title: split::Span::of(title, body.bytes),
        physical_children,
        stored_entries: branch_entries,
        leaf_count: n,
        basket_bytes,
        basket_entries,
        basket_seeks,
        baskets,
        resident,
        leaf_offsets: offset_len != 0 && element.is_none(),
        capacity,
        leaf_classes,
        branch_version,
        fill_version,
        io_version,
        primitive,
        object,
        class_start,
        class_len,
        element,
        fixed,
        counter,
        cstring,
        counted: counted.filter(|_| common && offset_len != 0),
        readable: fixed.is_some()
            || cstring.is_some()
            || (common && scalar && (!object || offset_len > 0)),
    })
}

impl<'a, S: ByteSource> TTree<'a, S> {
    /// Decode the optional stored index without changing the iteration order.
    pub fn index(&self) -> Result<Option<crate::TTreeIndex>, Error> {
        self.metadata
            .index
            .as_ref()
            .map(|location| {
                let bytes = location.bytes.name(self.metadata.bytes.as_slice());
                let wire = Wire::new(bytes, location.origin).in_compressed_unit(location.stored);
                crate::TTreeIndex::embedded(wire, self.file.memory_budget())
            })
            .transpose()
    }
    pub fn entries(&self) -> u64 {
        self.metadata.entries
    }
    pub fn name(&self) -> &[u8] {
        &self.metadata.bytes.as_slice()[self.metadata.tree_name_start
            ..self.metadata.tree_name_start + self.metadata.tree_name_len]
    }
    pub fn schema(&self) -> &Schema {
        &self.metadata.schema
    }
    pub fn prepare(&self, field: &FieldHandle) -> Result<PreparedRead<'a, S>, Error> {
        self.prepare_with_registry(field, &crate::DecoderRegistry::standard())
    }
    pub fn prepare_with_registry(
        &self,
        field: &FieldHandle,
        registry: &crate::DecoderRegistry,
    ) -> Result<PreparedRead<'a, S>, Error> {
        self.prepare_field(
            field,
            registry,
            &mut FieldPreparation {
                catalog: None,
                reserve_control: true,
            },
        )
    }
    fn prepare_field(
        &self,
        field: &FieldHandle,
        registry: &crate::DecoderRegistry,
        preparation: &mut FieldPreparation,
    ) -> Result<PreparedRead<'a, S>, Error> {
        self.file
            .check_cancelled("preparing TTree field", self.metadata.key_offset)
            .and_then(|()| self.prepare_selection(field, registry, preparation))
            .and_then(|plan| {
                self.file
                    .check_cancelled("preparing TTree field", self.metadata.key_offset)?;
                Ok(plan)
            })
            .map_err(|mut error| {
                error.read_context = Some(crate::ReadContext {
                    dataset_key_offset: self.metadata.key_offset,
                    field_index: self.schema().owns(field).then_some(field.index),
                    entries: None,
                    accounting: self.file.accounting(),
                });
                if let Some(context) = error.object_context_mut() {
                    context.key_offset = Some(self.metadata.key_offset);
                }
                error
            })
    }
    fn prepare_selection(
        &self,
        field: &FieldHandle,
        registry: &crate::DecoderRegistry,
        preparation: &mut FieldPreparation,
    ) -> Result<PreparedRead<'a, S>, Error> {
        if !self.schema().owns(field) {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "field belongs to another schema",
                self.metadata.key_offset,
                0,
            ));
        }
        let branch = self.metadata.branches.as_slice()[field.index];
        if !branch.readable {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "selected branch requires an unsupported layout",
                self.metadata.key_offset,
                0,
            ));
        }
        let budget = self.file.memory_budget();
        let source = branch
            .fixed
            .map_or(field.index, |layout| layout.source(field.index));
        let basket_branch = self.metadata.branches.as_slice()[source];
        let split_clones = if split::clones::is_selected(&self.metadata.branches, field.index) {
            let catalog = preparation.catalog(self.file)?;
            Some(split::clones::Plan::prepare(self, field, catalog)?)
        } else {
            validate_index(
                &self.metadata,
                basket_branch,
                self.file.source_begin(),
                self.file.source_end(),
                &budget,
            )?;
            None
        };
        if let Some(counter) = branch.counted.and_then(|leaf| leaf.counter_index) {
            validate_index(
                &self.metadata,
                self.metadata.branches.as_slice()[counter],
                self.file.source_begin(),
                self.file.source_end(),
                &budget,
            )?;
        }
        let vector = branch.element.and_then(|element| element.vector);
        let text = branch.element.and_then(|element| element.text);
        if branch.element.is_some() && split_clones.is_none() && vector.is_none() && text.is_none()
        {
            let catalog = preparation.catalog(self.file)?;
            split::validate_selection(&self.metadata.branches, field.index, catalog)?;
        }
        let decoder = if let Some(vector) = vector {
            let catalog = preparation.catalog(self.file)?;
            let source = catalog.vector_class(vector, vector.evidence().checksum)?;
            Some(registry.prepare(source, &budget, 0)?)
        } else if let Some(kind) = text {
            let catalog = preparation.catalog(self.file)?;
            Some(registry.prepare(
                catalog.string_class(kind, kind.evidence().checksum)?,
                &budget,
                0,
            )?)
        } else if branch.object {
            let catalog = preparation.catalog(self.file)?;
            let class = &self.metadata.bytes.as_slice()
                [branch.class_start..branch.class_start + branch.class_len];
            if crate::vector::VectorClass::named(class).is_some()
                || crate::StringEncoding::named(class).is_some()
            {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "unqualified TBranchObject transport for native class",
                    self.metadata.key_offset,
                    0,
                ));
            }
            let source = catalog.resolve(class, None)?;
            let selector = if registry.needs_collection_header(source.name(), source.version()) {
                self.collection_selector(branch, source.name())?
            } else {
                None
            };
            let element = selector
                .as_ref()
                .map(|selector| selector.resolve(catalog))
                .transpose()?;
            Some(registry.prepare_with_element(source, &budget, 0, element)?)
        } else {
            None
        };
        let (split_clones, output) = if let Some((plan, output)) = split_clones {
            (Some(plan), output)
        } else if let Some(decoder) = &decoder {
            if text.is_some() && decoder.schema().single_bytes().is_some() {
                (
                    None,
                    self.schema().leaf_selection(
                        &budget,
                        field,
                        self.metadata.classes().as_slice(),
                    )?,
                )
            } else if let Some(primitive) = vector.and_then(crate::vector::VectorClass::primitive)
                && decoder
                    .schema()
                    .single_primitive_sequence()
                    .is_some_and(|field| {
                        field.sequence_primitive() == Some(primitive)
                            && field.inner_dimensions() == Some(&[])
                    })
            {
                (
                    None,
                    self.schema().leaf_selection(
                        &budget,
                        field,
                        self.metadata.classes().as_slice(),
                    )?,
                )
            } else if matches!(vector, Some(crate::vector::VectorClass::Lorentz))
                && decoder.schema().single_record_sequence().is_some()
            {
                (
                    None,
                    decoder.schema().name_codec_field(
                        &budget,
                        self.name(),
                        self.metadata.classes().as_slice(),
                        field.name(),
                    )?,
                )
            } else {
                let schema = Schema::record(
                    &budget,
                    self.name(),
                    &[crate::RecordField {
                        name: field.name(),
                        value: crate::FieldType::Record(decoder.schema()),
                    }],
                )?;
                (None, schema.field_at(0).expect("one selected record"))
            }
        } else if branch.fixed.is_some() || branch.counted.is_some() || branch.cstring.is_some() {
            (
                None,
                self.schema()
                    .leaf_selection(&budget, field, self.metadata.classes().as_slice())?,
            )
        } else {
            (None, field.clone())
        };
        let charge = preparation
            .reserve_control
            .then(|| budget.reserve(std::mem::size_of::<PreparedRead<'a, S>>() as u64))
            .transpose()?;
        Ok(PreparedRead {
            file: self.file,
            metadata: self.metadata.clone(),
            field: output,
            physical: field.clone(),
            decoder,
            split_clones,
            member_projection: None,
            _charge: charge,
        })
    }
}
fn indexed_u64(m: &Metadata, table: layout::Index, index: usize) -> u64 {
    table.get(m.bytes.as_slice(), index)
}
fn indexed_u32(m: &Metadata, start: usize, index: usize) -> u32 {
    u32::from_be_bytes(
        m.bytes.as_slice()[start + index * 4..start + (index + 1) * 4]
            .try_into()
            .unwrap(),
    )
}

fn validate_index(
    m: &Metadata,
    b: Branch,
    begin: u64,
    end: u64,
    budget: &crate::MemoryBudget,
) -> Result<(), Error> {
    let bad = || {
        Error::new(
            ErrorKind::Malformed,
            "invalid basket index",
            m.key_offset,
            0,
        )
    };
    if indexed_u64(m, b.basket_entries, 0) != 0 || !b.resident.covers_tail(m, b) {
        return Err(bad());
    }
    let mut extents = BudgetArray::filled(budget, b.baskets, (0u64, 0u64), m.key_offset)?;
    for i in 0..b.baskets {
        let size = indexed_u32(m, b.basket_bytes, i);
        let seek = indexed_u64(m, b.basket_seeks, i);
        let start = indexed_u64(m, b.basket_entries, i);
        let stop = indexed_u64(m, b.basket_entries, i + 1);
        if size < 34
            || size > i32::MAX as u32
            || seek < begin
            || seek.checked_add(size as u64).is_none_or(|stop| stop > end)
            || start >= stop
            || stop > m.entries
        {
            return Err(bad());
        }
        extents.as_mut_slice()[i] = (seek, seek + size as u64);
    }
    extents
        .as_mut_slice()
        .sort_unstable_by_key(|extent| extent.0);
    if extents
        .as_slice()
        .windows(2)
        .any(|pair| pair[0].1 > pair[1].0)
    {
        return Err(bad());
    }
    Ok(())
}

/// Reusable frozen selection. Each reader uses the file owner's existing budget.
pub struct PreparedRead<'a, S> {
    file: &'a RootFile<S>,
    metadata: Rc<Metadata>,
    field: FieldHandle,
    physical: FieldHandle,
    decoder: Option<crate::PreparedDecoder>,
    split_clones: Option<split::clones::Plan>,
    member_projection: Option<Rc<members::MemberProjection<'a, S>>>,
    _charge: Option<Reservation>,
}
/// Physical work required by this prepared field selection. Event batches
/// may cross these independently indexed, fully fetched decode units.
pub struct ReadExplanation<'a> {
    pub physical_branch: &'a [u8],
    pub basket_count: usize,
    pub basket_index_capacity: usize,
    pub reads_complete_baskets: bool,
    /// A member selection decodes its enclosing ROOT object before pruning.
    pub decodes_enclosing_object: bool,
    metadata: &'a Metadata,
    primary: usize,
    counter: Option<usize>,
    split_clones: Option<&'a split::clones::Plan>,
    split_members: Option<&'a [(usize, usize)]>,
}

/// One physical branch used to assemble a selected field.
pub struct ReadBranch<'a> {
    pub name: &'a [u8],
    pub basket_count: usize,
    pub basket_index_capacity: usize,
    pub uses_entry_offsets: bool,
    pub is_count: bool,
}
impl<'a> ReadExplanation<'a> {
    /// All physical branches required by this selection, with the count first
    /// for split collections. Each branch has an independent basket index.
    pub fn branches(&self) -> impl Iterator<Item = ReadBranch<'a>> + '_ {
        self.counter
            .map(|index| (index, true))
            .into_iter()
            .chain(
                (self.split_clones.is_none() && self.split_members.is_none())
                    .then_some((self.primary, false)),
            )
            .chain(
                self.split_members
                    .into_iter()
                    .flatten()
                    .map(|&(branch, _)| (branch, false)),
            )
            .chain(
                self.split_clones
                    .into_iter()
                    .flat_map(|plan| plan.branches()),
            )
            .map(|(index, is_count)| {
                let branch = self.metadata.branches.as_slice()[index];
                ReadBranch {
                    name: branch.physical_name(self.metadata.bytes.as_slice()),
                    basket_count: branch.basket_count(),
                    basket_index_capacity: branch.capacity,
                    uses_entry_offsets: branch.uses_entry_offsets(),
                    is_count,
                }
            })
    }
}
impl<'a, S: ByteSource> PreparedRead<'a, S> {
    /// Resolve an application's borrowed mapping against this selection's
    /// logical output. This does not change the selected ROOT representation.
    pub fn prepare_mapping<M: crate::EventMapping>(
        &self,
    ) -> Result<crate::PreparedMapping<M>, Error> {
        crate::PreparedMapping::new(
            self.field(),
            crate::ReadContext {
                dataset_key_offset: self.metadata.key_offset,
                field_index: Some(self.physical.index),
                entries: None,
                accounting: self.file.accounting(),
            },
            self.file.memory_budget(),
        )
    }
    pub fn field(&self) -> &FieldHandle {
        self.member_projection
            .as_ref()
            .map_or(&self.field, |plan| &plan.field)
    }
    pub fn schema(&self) -> &Schema {
        self.field().schema()
    }
    pub fn source_field(&self) -> &FieldHandle {
        &self.physical
    }
    /// The stored object class or the contained class of a split sequence.
    pub fn source_class(&self) -> Option<&crate::SourceClass> {
        self.decoder
            .as_ref()
            .map(|d| d.source_class())
            .or_else(|| self.split_clones.as_ref().map(|plan| plan.source()))
            .or_else(|| {
                self.member_projection
                    .as_ref()
                    .and_then(|plan| plan.split_source())
            })
    }
    pub fn interpretation(&self) -> Option<crate::DecoderInterpretation> {
        self.decoder
            .as_ref()
            .map(|decoder| decoder.interpretation())
    }
    /// The stored transport for a decoded object or split projection.
    pub fn transport(&self) -> Option<crate::DecodeTransport> {
        self.decoder
            .as_ref()
            .map(|decoder| decoder.transport())
            .or_else(|| {
                self.metadata.branches.as_slice()[self.physical.index]
                    .element
                    .is_some()
                    .then_some(crate::DecodeTransport::Split)
            })
    }
    pub fn explain(&self) -> ReadExplanation<'_> {
        let physical = self.metadata.branches.as_slice()[self.physical.index];
        let source = physical.fixed.map_or(self.physical.index, |layout| {
            layout.source(self.physical.index)
        });
        let split_members = self
            .member_projection
            .as_ref()
            .and_then(|plan| plan.split_fields());
        let index = self.split_clones.as_ref().map_or_else(
            || {
                split_members
                    .and_then(|fields| fields.first())
                    .map_or(source, |&(branch, _)| branch)
            },
            |plan| plan.primary(self.physical.index, &self.metadata.branches),
        );
        let branch = self.metadata.branches.as_slice()[index];
        ReadExplanation {
            physical_branch: branch.physical_name(self.metadata.bytes.as_slice()),
            basket_count: branch.basket_count(),
            basket_index_capacity: branch.capacity,
            reads_complete_baskets: true,
            decodes_enclosing_object: self.member_projection.is_some() && self.decoder.is_some(),
            metadata: &self.metadata,
            primary: index,
            counter: branch.counted.and_then(|leaf| leaf.counter_index),
            split_clones: self.split_clones.as_ref(),
            split_members,
        }
    }
    /// Entry range, event cap, and desired decoded byte target are independent
    /// controls. Neither target silently increases the hard owner limit.
    pub fn reader(
        &self,
        range: Range<u64>,
        event_cap: usize,
        byte_target: usize,
    ) -> Result<BatchReader<'a, S>, Error> {
        self.file
            .check_cancelled("creating event batch reader", self.metadata.key_offset)?;
        let branch = self.metadata.branches.as_slice()[self.physical.index];
        let row_bytes = if self.member_projection.is_some()
            || self.decoder.is_some()
            || self.split_clones.is_some()
            || branch.fixed.is_some()
            || branch.counted.is_some()
            || branch.cstring.is_some()
        {
            self.schema().row_bytes()?
        } else if let Some(Shape::Primitive(kind)) = self.field.shape() {
            kind.width()
        } else {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "scalar plan has no primitive shape",
            ));
        };
        if range.start > range.end
            || range.end > self.metadata.entries
            || event_cap == 0
            || byte_target < row_bytes
        {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "invalid entry range or batch targets",
                self.metadata.key_offset,
                0,
            ));
        }
        let charge = self
            .file
            .memory_budget()
            .reserve(std::mem::size_of::<BatchReader<'a, S>>() as u64)?;
        Ok(BatchReader {
            file: self.file,
            metadata: self.metadata.clone(),
            field: self.field.clone(),
            physical: self.physical.clone(),
            decoder: self.decoder.clone(),
            split_clones: self.split_clones.clone(),
            member_projection: self.member_projection.clone(),
            next: range.start,
            end: range.end,
            cap: event_cap.min(byte_target / row_bytes),
            fetch: None,
            failed: false,
            _charge: charge,
        })
    }
}
/// A cursor over an entry range of a prepared TTree branch.
pub struct BatchReader<'a, S> {
    file: &'a RootFile<S>,
    metadata: Rc<Metadata>,
    field: FieldHandle,
    physical: FieldHandle,
    decoder: Option<crate::PreparedDecoder>,
    split_clones: Option<split::clones::Plan>,
    member_projection: Option<Rc<members::MemberProjection<'a, S>>>,
    next: u64,
    end: u64,
    cap: usize,
    fetch: Option<parallel::FetchPlan<S>>,
    failed: bool,
    _charge: Reservation,
}
impl<'a, S: ByteSource> BatchReader<'a, S> {
    /// Entry at which the next batch would start, including after cancellation.
    pub fn next_entry(&self) -> u64 {
        self.next
    }

    pub fn batches(&mut self) -> Batches<'_, 'a, S> {
        Batches {
            reader: self,
            stopped: false,
        }
    }
    pub fn try_next_batch(&mut self) -> Result<Option<EventBatch>, Error> {
        if self.failed || self.next == self.end {
            return Ok(None);
        }
        let (count, result) = fit_batch(self.next..self.end, self.cap, |count| self.decode(count));
        match result.and_then(|batch| {
            self.file
                .check_cancelled("publishing event batch", self.metadata.key_offset)?;
            Ok(batch)
        }) {
            Ok(batch) => {
                self.next += count as u64;
                Ok(Some(batch))
            }
            Err(mut error) => {
                self.failed = error.kind != ErrorKind::ResourceLimit;
                if error.read_context.is_none() {
                    error.read_context = Some(crate::ReadContext {
                        dataset_key_offset: self.metadata.key_offset,
                        field_index: Some(self.physical.index),
                        entries: Some(self.next..self.next + count as u64),
                        accounting: self.file.accounting(),
                    });
                }
                Err(error)
            }
        }
    }
    fn decode(&self, count: usize) -> Result<EventBatch, Error> {
        self.decode_using(
            count,
            &mut ReadWindow {
                cache: &mut BasketCache::default(),
                selected: None,
            },
        )
    }
    fn decode_using(&self, count: usize, window: &mut ReadWindow<'_>) -> Result<EventBatch, Error> {
        self.file
            .check_cancelled("decoding event batch", self.metadata.key_offset)?;
        if let Some(plan) = &self.member_projection {
            return plan.decode(self, count, window);
        }
        self.decode_body(count, window)
    }

    fn decode_body(&self, count: usize, window: &mut ReadWindow<'_>) -> Result<EventBatch, Error> {
        if let Some(plan) = &self.split_clones {
            return plan.decode(self, count, window);
        }
        if let Some(decoder) = &self.decoder {
            return self
                .decode_records(count, decoder, window)
                .map_err(|error| {
                    decoder.annotate(error, Some(self.metadata.key_offset), "event batch")
                });
        }
        if let Some(capacity) = self.metadata.branches.as_slice()[self.physical.index].cstring {
            return strings::decode(self, capacity, count, window);
        }
        if let Some(leaf) = self.metadata.branches.as_slice()[self.physical.index].counted {
            return counted::decode(self, leaf, count, window);
        }
        if let Some(layout) = self.metadata.branches.as_slice()[self.physical.index].fixed {
            return fixed::decode(self, layout, count, window);
        }
        let budget = self.file.memory_budget();
        let charge = EventBatch::reserve_control(&budget)?;
        use crate::batch::BatchScalar;
        let encoding = self.metadata.branches.as_slice()[self.physical.index].scalar_encoding();
        let values =
            match self.field.shape() {
                Some(Shape::Primitive(PrimitiveType::F32))
                    if encoding == crate::leaf::Encoding::Float16 =>
                {
                    BatchScalar::F32(self.decode_scalar(count, window, 0., |bytes| {
                        Some(crate::leaf::float16(bytes))
                    })?)
                }
                Some(Shape::Primitive(PrimitiveType::F64))
                    if encoding == crate::leaf::Encoding::Double32 =>
                {
                    BatchScalar::F64(self.decode_scalar(count, window, 0., |bytes| {
                        Some(f64::from(f32::from_be_bytes(bytes)))
                    })?)
                }
                Some(Shape::Primitive(PrimitiveType::Bool)) => BatchScalar::Bool(
                    self.decode_scalar(count, window, false, |[byte]| match byte {
                        0 => Some(false),
                        1 => Some(true),
                        _ => None,
                    })?,
                ),
                Some(Shape::Primitive(PrimitiveType::I8)) => BatchScalar::I8(self.decode_scalar(
                    count,
                    window,
                    0,
                    |bytes| Some(i8::from_be_bytes(bytes)),
                )?),
                Some(Shape::Primitive(PrimitiveType::U8)) => BatchScalar::U8(self.decode_scalar(
                    count,
                    window,
                    0,
                    |bytes| Some(u8::from_be_bytes(bytes)),
                )?),
                Some(Shape::Primitive(PrimitiveType::I16)) => BatchScalar::I16(
                    self.decode_scalar(count, window, 0, |bytes| Some(i16::from_be_bytes(bytes)))?,
                ),
                Some(Shape::Primitive(PrimitiveType::U16)) => BatchScalar::U16(
                    self.decode_scalar(count, window, 0, |bytes| Some(u16::from_be_bytes(bytes)))?,
                ),
                Some(Shape::Primitive(PrimitiveType::I32)) => BatchScalar::I32(
                    self.decode_scalar(count, window, 0, |bytes| Some(i32::from_be_bytes(bytes)))?,
                ),
                Some(Shape::Primitive(PrimitiveType::U32)) => BatchScalar::U32(
                    self.decode_scalar(count, window, 0, |bytes| Some(u32::from_be_bytes(bytes)))?,
                ),
                Some(Shape::Primitive(PrimitiveType::I64)) => BatchScalar::I64(
                    self.decode_scalar(count, window, 0, |bytes| Some(i64::from_be_bytes(bytes)))?,
                ),
                Some(Shape::Primitive(PrimitiveType::U64)) => BatchScalar::U64(
                    self.decode_scalar(count, window, 0, |bytes| Some(u64::from_be_bytes(bytes)))?,
                ),
                Some(Shape::Primitive(PrimitiveType::F32)) => {
                    BatchScalar::F32(self.decode_scalar(count, window, 0., |bytes| {
                        Some(f32::from_be_bytes(bytes))
                    })?)
                }
                Some(Shape::Primitive(PrimitiveType::F64)) => {
                    BatchScalar::F64(self.decode_scalar(count, window, 0., |bytes| {
                        Some(f64::from_be_bytes(bytes))
                    })?)
                }
                _ => {
                    return Err(Error::codec(
                        ErrorKind::InvalidRequest,
                        "scalar plan has no primitive shape",
                    ));
                }
            };
        Ok(EventBatch::new(
            self.field.clone(),
            self.next,
            values,
            charge,
        ))
    }
    fn decode_scalar<T: Copy, const WIDTH: usize>(
        &self,
        count: usize,
        window: &mut ReadWindow<'_>,
        initial: T,
        convert: fn([u8; WIDTH]) -> Option<T>,
    ) -> Result<BudgetArray<T>, Error> {
        match self.decode_scalar_with(count, window, initial, convert, self.fetch.as_ref()) {
            Err(error) if self.fetch.is_some() && error.kind == ErrorKind::ResourceLimit => {
                // Release speculative reads before retrying the same interval.
                self.decode_scalar_with(count, window, initial, convert, None)
            }
            result => result,
        }
    }

    fn decode_scalar_with<T: Copy, const WIDTH: usize>(
        &self,
        count: usize,
        window: &mut ReadWindow<'_>,
        initial: T,
        convert: fn([u8; WIDTH]) -> Option<T>,
        fetch: Option<&parallel::FetchPlan<S>>,
    ) -> Result<BudgetArray<T>, Error> {
        let budget = self.file.memory_budget();
        let mut values = BudgetArray::filled(&budget, count, initial, self.metadata.key_offset)?;
        let branch = self.metadata.branches.as_slice()[self.physical.index];
        let layout = branch.scalar_layout(WIDTH);
        let split_bits = branch.element.is_some_and(|element| element.offset_table);
        self.visit_entries(
            branch,
            layout,
            count,
            window,
            fetch,
            |basket, entry, row, range| {
                let raw = basket.raw;
                let bad_value = |kind, reason| {
                    let mut error = basket.value_error(range.clone(), kind, reason);
                    error.read_context = Some(crate::ReadContext {
                        dataset_key_offset: self.metadata.key_offset,
                        field_index: Some(self.physical.index),
                        entries: Some(entry..entry + 1),
                        accounting: budget.snapshot(),
                    });
                    error
                };
                let value = &raw[range.clone()];
                if split_bits && value.get(3).is_some_and(|byte| byte & 16 != 0) {
                    return Err(bad_value(
                        ErrorKind::Unsupported,
                        "persistent reference in split TObject status",
                    ));
                }
                let bytes = value
                    .try_into()
                    .map_err(|_| bad_value(ErrorKind::Malformed, "scalar entry byte width"))?;
                values.as_mut_slice()[row] = convert(bytes).ok_or_else(|| {
                    bad_value(ErrorKind::Malformed, "invalid Boolean scalar byte")
                })?;
                Ok(())
            },
        )?;
        Ok(values)
    }
}
/// Iterates over decoded batches until the first error or the end of the range.
///
/// After a memory limit error, drop the iterator and any batches you no longer
/// need. Retry the same entries with [`BatchReader::try_next_batch`].
pub struct Batches<'r, 'a, S> {
    reader: &'r mut BatchReader<'a, S>,
    stopped: bool,
}
impl<S: ByteSource> Iterator for Batches<'_, '_, S> {
    type Item = Result<EventBatch, Error>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.stopped {
            return None;
        }
        match self.reader.try_next_batch() {
            Ok(Some(b)) => Some(Ok(b)),
            Ok(None) => {
                self.stopped = true;
                None
            }
            Err(e) => {
                self.stopped = true;
                Some(Err(e))
            }
        }
    }
}
impl<S: ByteSource> std::iter::FusedIterator for Batches<'_, '_, S> {}

impl Branch {
    fn scalar_encoding(&self) -> crate::leaf::Encoding {
        use crate::leaf::Encoding;
        if self.leaf_classes & (LeafClass::Float16.mask() | LeafClass::Float16V1.mask()) != 0 {
            Encoding::Float16
        } else if self.leaf_classes & (LeafClass::Double32.mask() | LeafClass::Double32V1.mask())
            != 0
        {
            Encoding::Double32
        } else {
            Encoding::Native
        }
    }

    fn uses_entry_offsets(&self) -> bool {
        self.leaf_offsets || self.element.is_some_and(|element| element.offset_table)
    }

    // A fixed-width value can still have an entry table. This applies
    // to a count leaf both on its own and as an array dependency.
    fn scalar_layout(&self, width: usize) -> BasketEntries {
        if self.uses_entry_offsets() {
            BasketEntries::Offsets
        } else {
            BasketEntries::Fixed(width)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BasketEntries {
    Fixed(usize),
    Offsets,
    PossiblyEmpty,
}
#[derive(Clone, Copy, Default)]
struct BasketView {
    key_bytes: usize,
    last: usize,
    table: Option<usize>,
    rows: usize,
}
struct LoadedBasket {
    raw: BudgetBuffer,
    offset: u64,
    stored: Option<crate::compression::StoredExtent>,
    view: BasketView,
}
/// A borrowed view over either a decoded TKey or data inside a TTree.
struct BasketRef<'a> {
    raw: &'a [u8],
    offset: u64,
    stored: Option<crate::compression::StoredExtent>,
    view: BasketView,
    offsets: Option<&'a [u8]>,
}
impl LoadedBasket {
    fn as_ref(&self) -> BasketRef<'_> {
        let raw = self.raw.as_slice();
        BasketRef {
            raw: &raw[..self.view.last],
            offset: self.offset,
            stored: self.stored,
            view: self.view,
            offsets: self.view.table.map(|at| &raw[at..at + self.view.rows * 4]),
        }
    }
}
impl BasketRef<'_> {
    fn value_error(&self, bytes: Range<usize>, kind: ErrorKind, reason: &'static str) -> Error {
        self.attribute(Error::new(
            kind,
            reason,
            self.offset + bytes.start as u64,
            bytes.len() as u64,
        ))
    }

    fn attribute(&self, error: Error) -> Error {
        match self.stored {
            Some(stored) => stored.attribute(error),
            None => error,
        }
    }
    fn wire(&self, range: Range<usize>) -> Wire<'_> {
        let origin = self.offset + range.start as u64;
        Wire::new(&self.raw[range], origin).in_compressed_unit(self.stored)
    }
}
struct BasketHeader {
    record: usize,
    object_bytes: usize,
    key_bytes: usize,
    position: u64,
    parent: u64,
    entry_size: usize,
    rows: usize,
    last: usize,
    flag: u8,
}
impl BasketHeader {
    fn read(b: &mut Wire<'_>, branch: &[u8], tree: &[u8]) -> Result<Self, Error> {
        let start = b.at;
        let record = b.u32()? as usize;
        let wide = match b.u16()? {
            2..=4 => false,
            1002..=1004 => true,
            _ => return Err(b.unsupported("basket key version")),
        };
        let object_bytes = b.u32()? as usize;
        b.take(4)?;
        let key_bytes = b.u16()? as usize;
        b.take(2)?;
        let position = |wire: &mut Wire<'_>| {
            if wide {
                wire.u64()
            } else {
                wire.u32().map(u64::from)
            }
        };
        let self_position = position(b)?;
        let parent = position(b)?;
        if b.string()? != b"TBasket" || b.string()? != branch || b.string()? != tree {
            return Err(b.bad("basket class or branch identity"));
        }
        if !matches!(b.u16()?, 2 | 3) {
            return Err(b.unsupported("TBasket version"));
        }
        // TBasket::Streamer grows fBufferSize to fLast on read. The stored
        // hint can be smaller than the data in uproot and oxyroot baskets.
        // Bound reads by the key and logical payload extents below.
        let _buffer_size = b.count()?;
        let entry_size = b.count()?;
        let rows = b.count()?;
        let last = b.count()?;
        let flag = b.u8()?;
        if b.at - start != key_bytes || last < key_bytes {
            return Err(b.bad("inconsistent basket framing or payload size"));
        }
        Ok(Self {
            record,
            object_bytes,
            key_bytes,
            position: self_position,
            parent,
            entry_size,
            rows,
            last,
            flag,
        })
    }
}

// Only counted leaves and some character leaves allow adjacent equal offsets.
// Disk tables have one extra terminal slot, resident tables end at the last start.
fn check_offsets(
    offsets: &mut Wire<'_>,
    rows: usize,
    key_bytes: usize,
    last: usize,
) -> Result<bool, Error> {
    let mut previous = key_bytes;
    let mut empty = false;
    for i in 0..rows {
        let at = offsets.count()?;
        if (i == 0 && at != key_bytes) || at < previous || at > last {
            return Err(
                offsets.bad("basket entry offsets are outside data or not strictly ordered")
            );
        }
        empty |= (i > 0 && at == previous) || at == last;
        previous = at;
    }
    Ok(empty)
}
impl BasketView {
    fn load<S: ByteSource>(
        file: &RootFile<S>,
        metadata: &Metadata,
        branch: Branch,
        basket: usize,
        layout: BasketEntries,
    ) -> Result<LoadedBasket, Error> {
        Self::load_reusing(file, metadata, branch, basket, layout, None)
    }
    fn load_reusing<S: ByteSource>(
        file: &RootFile<S>,
        metadata: &Metadata,
        branch: Branch,
        basket: usize,
        layout: BasketEntries,
        reuse: Option<BudgetBuffer>,
    ) -> Result<LoadedBasket, Error> {
        let offset = indexed_u64(metadata, branch.basket_seeks, basket);
        let size = indexed_u32(metadata, branch.basket_bytes, basket) as usize;
        let budget = file.memory_budget();
        let (mut data, spare) = match reuse.filter(|b| b.len() >= size) {
            Some(buffer) if buffer.len() == size => (buffer, None),
            spare => (
                budget.allocate_at(size, "complete ROOT basket", offset)?,
                spare,
            ),
        };
        file.read_at(offset, data.as_mut_slice(), "TTree basket fetch")?;
        Self::validate(file, metadata, branch, basket, layout, data, spare)
    }

    fn validate<S: ByteSource>(
        file: &RootFile<S>,
        metadata: &Metadata,
        branch: Branch,
        basket: usize,
        layout: BasketEntries,
        data: BudgetBuffer,
        spare: Option<BudgetBuffer>,
    ) -> Result<LoadedBasket, Error> {
        let start = indexed_u64(metadata, branch.basket_entries, basket);
        let end = indexed_u64(metadata, branch.basket_entries, basket + 1);
        let entries = end - start;
        let offset = indexed_u64(metadata, branch.basket_seeks, basket);
        let size = data.len();
        let budget = file.memory_budget();
        let raw = data.as_slice();
        let names = metadata.bytes.as_slice();
        let tree =
            &names[metadata.tree_name_start..metadata.tree_name_start + metadata.tree_name_len];
        let branch = branch.physical_name(names);
        let mut b = Wire::new(raw, offset);
        let BasketHeader {
            record,
            object_bytes,
            key_bytes,
            position,
            parent,
            entry_size,
            rows,
            last,
            flag,
        } = BasketHeader::read(&mut b, branch, tree)?;
        if position != offset {
            return Err(b.bad("basket key self position"));
        }
        if parent >= crate::container::KEY_PARENT_LIMIT {
            return Err(b.unsupported("basket key process-ID offset"));
        }
        if parent != file.source_begin() {
            return Err(b.bad("basket parent directory identity"));
        }
        if rows as u64 != entries {
            return Err(b.bad("basket entry count differs from index"));
        }
        if flag != 0 {
            return Err(b.unsupported("basket flags or embedded representation"));
        }
        let logical = key_bytes
            .checked_add(object_bytes)
            .ok_or_else(|| b.bad("ROOT basket logical extent overflow"))?;
        if record != size || key_bytes > record || last > logical {
            return Err(b.bad("inconsistent basket framing or payload size"));
        }
        let fixed = if let BasketEntries::Fixed(width) = layout {
            if entry_size != width {
                return Err(b.unsupported("basket offset map or entry width"));
            }
            if last != logical || entries.checked_mul(width as u64) != Some(object_bytes as u64) {
                return Err(b.bad("inconsistent basket framing or payload size"));
            }
            true
        } else {
            false
        };
        let stored = (size < logical).then_some(crate::compression::StoredExtent {
            offset,
            bytes: size as u64,
        });
        let data = crate::compression::expand_unit(
            &data,
            key_bytes,
            object_bytes,
            &budget,
            offset,
            file.cancellation(),
            crate::compression::Unit::Basket(spare),
        )?
        .unwrap_or(data);
        // The allocation may outlive a larger basket. Validate offsets only
        // against this header's logical extent.
        let raw = &data.as_slice()[..logical];
        let table = if fixed {
            None
        } else {
            if entry_size < rows {
                return Err(Error::new(
                    ErrorKind::Malformed,
                    "basket offset capacity below entry count",
                    offset,
                    size as u64,
                ));
            }
            let mut offsets =
                Wire::new(&raw[last..], offset + last as u64).in_compressed_unit(stored);
            if offsets.count()? != rows + 1 || rows == 0 {
                return Err(offsets.bad("basket offset table length"));
            }
            let empty = check_offsets(&mut offsets, rows, key_bytes, last)?;
            if empty && layout != BasketEntries::PossiblyEmpty {
                return Err(
                    offsets.bad("basket entry offsets are outside data or not strictly ordered")
                );
            }
            // ROOT writes a zero sentinel. uproot writes the end of the
            // entry data, which must agree with the basket header's fLast.
            let terminal = offsets.u32()? as usize;
            if terminal != 0 && terminal != last {
                return Err(offsets.unsupported("basket terminal offset slot"));
            }
            offsets.finish()?;
            Some(last + 4)
        };
        Ok(LoadedBasket {
            raw: data,
            offset,
            stored,
            view: Self {
                key_bytes,
                last,
                table,
                rows,
            },
        })
    }
}
impl BasketRef<'_> {
    fn entry(&self, row: usize) -> std::ops::Range<usize> {
        let at = |i: usize| -> usize {
            let table = self.offsets.expect("object entry table");
            u32::from_be_bytes(table[i * 4..(i + 1) * 4].try_into().unwrap()) as usize
        };
        at(row)..if row + 1 == self.view.rows {
            self.view.last
        } else {
            at(row + 1)
        }
    }
}
