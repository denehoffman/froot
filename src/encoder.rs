use crate::resources::BudgetArray;
use crate::writer::metadata;
use crate::{
    BudgetBuffer, Error, ErrorKind, FieldHandle, FieldType, MemoryBudget, PrimitiveType,
    RecordField, RecordView, RegistrationPolicy, Reservation, Schema,
};
use std::rc::Rc;
mod branch;
pub use branch::TreeObject;
mod clones;
mod conventional;
mod strings;
mod vector;
pub use metadata::{Class as ClassDeclaration, Element as MemberDeclaration};

/// Exact wire version for an embedded member of an external class.
/// Persisted bases already carry their version in the class declaration.
pub struct ObjectMemberVersion {
    pub member: &'static [u8],
    pub version: u16,
}

/// The requested on-disk organization of an encoded object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeTransport {
    Objectwise,
    Memberwise,
    Split,
}

/// Directions/layouts are declared independently of any decoder registration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncoderCapabilities {
    pub objectwise: bool,
    pub memberwise: bool,
    pub split: bool,
}
impl EncoderCapabilities {
    pub const OBJECTWISE: Self = Self {
        objectwise: true,
        memberwise: false,
        split: false,
    };
}
/// The byte count and class-version prefix emitted for an encoded body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncoderFraming {
    Counted,
    UncountedVersion,
    /// A body without a class-version prefix.
    Unframed,
}

/// Caller-selected exact class/version/layout. No newest-version inference.
#[derive(Clone, Copy)]
pub struct EncodeTarget<'a> {
    pub name: &'a [u8],
    pub version: u16,
    pub transport: EncodeTransport,
}
impl<'a> EncodeTarget<'a> {
    pub fn string(encoding: crate::StringEncoding) -> EncodeTarget<'static> {
        let evidence = encoding.evidence();
        EncodeTarget::objectwise(evidence.name, evidence.version)
    }

    pub fn primitive_vector(kind: PrimitiveType) -> EncodeTarget<'static> {
        EncodeTarget::objectwise(
            crate::vector::VectorProfile::for_kind(kind).name,
            crate::vector::CLASS_VERSION,
        )
    }
    pub fn objectwise(name: &'a [u8], version: u16) -> Self {
        Self {
            name,
            version,
            transport: EncodeTransport::Objectwise,
        }
    }
}

/// Qualified output declaration, retained independently of source metadata.
#[derive(Clone, Copy)]
pub struct TargetClass {
    declaration: &'static metadata::Class,
    external_objects: Option<&'static [ObjectMemberVersion]>,
}
impl std::fmt::Debug for TargetClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TargetClass")
            .field("name", &String::from_utf8_lossy(self.name()))
            .field("version", &self.version())
            .field("checksum", &self.checksum())
            .finish()
    }
}
/// The output class, stage and affected entries for an encoding error.
#[derive(Debug, Clone)]
pub struct EncodeErrorContext {
    pub target: TargetClass,
    pub stage: &'static str,
    pub entries: Option<std::ops::Range<u64>>,
    pub accounting: crate::Accounting,
}
fn annotate(
    mut error: Error,
    target: TargetClass,
    stage: &'static str,
    budget: &MemoryBudget,
) -> Error {
    if error.encode_context().is_none() {
        error.set_encode_context(EncodeErrorContext {
            target,
            stage,
            entries: None,
            accounting: budget.snapshot(),
        });
    }
    error
}
impl TargetClass {
    pub(crate) fn declaration(self) -> &'static metadata::Class {
        self.declaration
    }

    fn same_declaration(self, other: Self) -> bool {
        std::ptr::eq(self.declaration, other.declaration)
            && match (self.external_objects, other.external_objects) {
                (Some(left), Some(right)) => std::ptr::eq(left, right),
                (None, None) => true,
                _ => false,
            }
    }
    pub fn name(&self) -> &'static [u8] {
        self.declaration.name
    }
    pub fn version(&self) -> u16 {
        self.declaration.version as u16
    }
    pub fn checksum(&self) -> u32 {
        self.declaration.checksum
    }
    pub(crate) fn is_external(self) -> bool {
        self.external_objects.is_some()
    }

    pub fn members(&self) -> impl ExactSizeIterator<Item = TargetMember> {
        self.declaration
            .elements
            .iter()
            .map(|element| TargetMember {
                element,
                external_objects: self.external_objects,
            })
    }
}
/// Source-style metadata describes the declared class, not arbitrary custom
/// codec bytes. The selected encoder remains responsible for that wire body.
pub struct TargetMember {
    element: &'static metadata::Element,
    external_objects: Option<&'static [ObjectMemberVersion]>,
}
impl TargetMember {
    pub fn name(&self) -> &'static [u8] {
        self.element.name
    }
    pub fn type_name(&self) -> &'static [u8] {
        self.element.type_name
    }
    pub fn type_code(&self) -> u32 {
        self.element.type_code
    }
    pub fn child_target(&self) -> Option<EncodeTarget<'static>> {
        if self.element.kind == b"TStreamerSTL" {
            return crate::vector::VectorProfile::named(self.element.type_name)
                .filter(|profile| {
                    profile.qualified_member(
                        self.element.type_name,
                        self.element.type_code,
                        self.element.stl,
                    )
                })
                .map(|profile| EncodeTarget::primitive_vector(profile.kind));
        }
        let name = if self.element.base_version.is_some() {
            self.element.name
        } else {
            self.element.type_name
        };
        let version = self.element.base_version.map(|v| v as u16).or_else(|| {
            match self.external_objects {
                Some(objects) => objects
                    .iter()
                    .find(|binding| binding.member == self.element.name)
                    .map(|binding| binding.version),
                None => (name == b"TVector3").then_some(3),
            }
        })?;
        Some(EncodeTarget::objectwise(name, version))
    }
}

/// Prepare an encoder independently of decoder registrations, resolving input
/// fields and exact child targets before processing values.
pub trait EncoderFactory {
    fn prepare(&self, request: &EncodeRequest<'_>) -> Result<PreparedEncoder, Error>;
}
/// Encode transient input already bound to this plan's logical schema. Reuse
/// handles resolved from that schema during preparation; no source-name lookup
/// or recursive schema validation is needed in the event loop.
pub trait EncoderPlan {
    /// Check value constraints on bound input before the writer reserves
    /// output or accepts rows. This may run again after an admission failure.
    /// Keep encoding state changes in `encode`.
    fn preflight(&self, _input: RecordView<'_>) -> Result<(), Error> {
        Ok(())
    }
    fn encode(&self, input: RecordView<'_>, output: &mut EncodeContext<'_>) -> Result<(), Error>;
}
#[derive(Clone)]
struct Registration {
    name: Vec<u8>,
    version: u16,
    factory: Rc<dyn EncoderFactory>,
    external: Option<TargetClass>,
}
/// Caller-owned configuration; frozen plans do not consult it during writes.
#[derive(Clone)]
pub struct EncoderRegistry {
    entries: Vec<Registration>,
}
impl EncoderRegistry {
    fn registration(&self, target: EncodeTarget<'_>) -> Option<&Registration> {
        self.entries
            .iter()
            .find(|entry| entry.name == target.name && entry.version == target.version)
    }
    fn target_class(
        target: EncodeTarget<'_>,
        registration: Option<&Registration>,
    ) -> Option<TargetClass> {
        registration.and_then(|entry| entry.external).or_else(|| {
            metadata::declaration(target.name, target.version)
                .filter(|class| {
                    matches!(
                        class.name,
                        b"TObject" | b"TVector3" | b"TLorentzVector" | b"TClonesArray"
                    ) || crate::vector::VectorClass::named(class.name).is_some()
                        || crate::StringEncoding::named(class.name).is_some()
                })
                .map(|declaration| TargetClass {
                    declaration,
                    external_objects: None,
                })
        })
    }
    pub fn empty() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
    pub fn standard() -> Self {
        let mut registry = Self::empty();
        for (name, version) in branch::STANDARD {
            registry.entries.push(Registration {
                name: name.to_vec(),
                version,
                factory: Rc::new(Standard),
                external: None,
            });
        }
        registry
    }
    pub fn register(
        &mut self,
        name: &[u8],
        version: u16,
        factory: Rc<dyn EncoderFactory>,
        policy: RegistrationPolicy,
    ) -> Result<(), Error> {
        self.register_entry(name, version, None, factory, policy)
    }
    /// Register a caller-supplied class dictionary and its exact objectwise
    /// encoder. Supply one version binding for every embedded object member.
    pub fn register_declared(
        &mut self,
        declaration: &'static ClassDeclaration,
        objects: &'static [ObjectMemberVersion],
        factory: Rc<dyn EncoderFactory>,
        policy: RegistrationPolicy,
    ) -> Result<(), Error> {
        let valid_name = |name: &[u8]| !name.is_empty() && !name.contains(&0);
        let members = declaration.elements;
        let embedded = members
            .iter()
            .filter(|member| member.kind == b"TStreamerObject")
            .count();
        if metadata::has_builtin_name(declaration.name)
            || declaration.name.len() > 254
            || !(1..0x4000).contains(&declaration.version)
            || members.len() > 64
            || embedded != objects.len()
            || members.iter().enumerate().any(|(index, member)| {
                !valid_name(member.name)
                    || !valid_name(member.type_name)
                    || (member.base_version.is_some() && member.name == b"TClonesArray")
                    || (member.kind == b"TStreamerObject" && member.type_name == b"TClonesArray")
                    || member.name.len() > i16::MAX as usize
                    || member.title.len() > i16::MAX as usize
                    || member.type_name.len() > i16::MAX as usize
                    || members[..index]
                        .iter()
                        .any(|other| other.name == member.name)
                    || (member.kind == b"TStreamerObject"
                        && objects
                            .iter()
                            .filter(|binding| {
                                binding.member == member.name
                                    && (1..0x4000).contains(&binding.version)
                            })
                            .count()
                            != 1)
            })
        {
            return Err(Error::codec(
                ErrorKind::Configuration,
                "invalid external class declaration or child bindings",
            ));
        }
        let target = TargetClass {
            declaration,
            external_objects: Some(objects),
        };
        self.register_entry(
            target.name(),
            target.version(),
            Some(target),
            factory,
            policy,
        )
    }
    fn register_entry(
        &mut self,
        name: &[u8],
        version: u16,
        external: Option<TargetClass>,
        factory: Rc<dyn EncoderFactory>,
        policy: RegistrationPolicy,
    ) -> Result<(), Error> {
        if name.is_empty() || name.contains(&0) {
            return Err(Error::codec(
                ErrorKind::Configuration,
                "invalid encoder class name",
            ));
        }
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.name == name && e.version == version)
        {
            if policy == RegistrationPolicy::RejectConflict {
                return Err(Error::codec(
                    ErrorKind::Configuration,
                    "conflicting encoder registration",
                ));
            }
            entry.factory = factory;
            if external.is_some() {
                entry.external = external;
            }
        } else {
            self.entries.push(Registration {
                name: name.to_vec(),
                version,
                factory,
                external,
            });
        }
        Ok(())
    }
    pub fn prepare(
        &self,
        target: EncodeTarget<'_>,
        budget: &MemoryBudget,
    ) -> Result<PreparedEncoder, Error> {
        // One retained static declaration scope shared by every child plan.
        let scope = Rc::new(budget.reserve(
            metadata::Profile::for_target(Some(target.name)).resident_bytes()
                + (2 * std::mem::size_of::<usize>() + std::mem::size_of::<Reservation>()) as u64,
        )?);
        self.prepare_at(target, budget, &scope, 0)
    }
    fn prepare_at(
        &self,
        target: EncodeTarget<'_>,
        budget: &MemoryBudget,
        scope: &Rc<Reservation>,
        depth: usize,
    ) -> Result<PreparedEncoder, Error> {
        if depth > 64 {
            return Err(Error::codec(
                ErrorKind::Unsupported,
                "recursive encoder dependencies",
            ));
        }
        if target.transport != EncodeTransport::Objectwise {
            return Err(Error::codec(
                ErrorKind::Unsupported,
                "encoder transport is not qualified",
            ));
        }
        let registration = self.registration(target);
        let resolved = Self::target_class(target, registration).ok_or_else(|| {
            Error::codec(
                ErrorKind::Unsupported,
                "output class/version has no qualified declaration",
            )
        })?;
        let request = EncodeRequest {
            target: resolved,
            registry: self,
            budget,
            scope,
            depth,
        };
        let registration = registration.ok_or_else(|| {
            request.error(ErrorKind::Unsupported, "no exact encoder registration")
        })?;
        let plan = registration
            .factory
            .prepare(&request)
            .map_err(|error| annotate(error, request.target, "prepare", budget))?;
        if !std::ptr::eq(plan.data.budget.identity(), budget.identity())
            || !plan.target().same_declaration(resolved)
        {
            return Err(request.error(
                ErrorKind::InvalidHandle,
                "encoder factory substituted a foreign target or owner",
            ));
        }
        Ok(plan)
    }
}

/// Target declaration and shared resources available to an encoder factory.
pub struct EncodeRequest<'a> {
    target: TargetClass,
    registry: &'a EncoderRegistry,
    budget: &'a MemoryBudget,
    scope: &'a Rc<Reservation>,
    depth: usize,
}
impl EncodeRequest<'_> {
    pub fn target(&self) -> TargetClass {
        self.target
    }
    pub fn memory_budget(&self) -> MemoryBudget {
        self.budget.clone()
    }
    pub fn prepare_child(&self, name: &[u8], version: u16) -> Result<PreparedEncoder, Error> {
        if !self
            .target
            .members()
            .filter_map(|m| m.child_target())
            .any(|t| t.name == name && t.version == version)
        {
            return Err(self.error(
                ErrorKind::InvalidRequest,
                "child target conflicts with class declaration",
            ));
        }
        self.prepare_target(EncodeTarget::objectwise(name, version))
    }
    fn prepare_target(&self, target: EncodeTarget<'_>) -> Result<PreparedEncoder, Error> {
        self.registry
            .prepare_at(target, self.budget, self.scope, self.depth + 1)
    }
    /// The maximum body capacity is explicit and enforced by bounded output.
    /// Child targets must cover every declared base/object member. Additional
    /// plan-owned allocations use this owner's budget before allocation.
    pub fn finish<P: EncoderPlan + 'static>(
        &self,
        schema: Schema,
        framing: EncoderFraming,
        capabilities: EncoderCapabilities,
        body_capacity: usize,
        children: &[PreparedEncoder],
        plan: P,
    ) -> Result<PreparedEncoder, Error> {
        let bound_children = self.bind_children(&schema, children.iter())?;
        self.finish_bound(
            schema,
            framing,
            capabilities,
            body_capacity,
            bound_children,
            plan,
        )
    }

    // An explicit factory may supply plans in any order. Each child must bind
    // exactly once, even when several members have the same declared class.
    fn bind_children<'a>(
        &self,
        schema: &Schema,
        children: impl Iterator<Item = &'a PreparedEncoder> + Clone,
    ) -> Result<BudgetArray<Option<PreparedChild>>, Error> {
        if matches!(
            self.target.name(),
            b"TClonesArray" | crate::vector::LORENTZ_NAME
        ) {
            return Err(self.error(
                ErrorKind::Unsupported,
                "collection encoding requires a bound element target",
            ));
        }
        let count = children.clone().count();
        if count > self.target.members().len() {
            return Err(self.error(ErrorKind::InvalidRequest, "extra child encoder targets"));
        }
        let mut required = 0;
        let mut used = BudgetArray::filled(self.budget, count, false, 0)?;
        let mut bound_children = BudgetArray::empty_slots(self.budget, count)?;
        for member in self.target.members() {
            let Some(target) = member.child_target() else {
                continue;
            };
            let registration = self.registry.registration(target);
            let declared =
                EncoderRegistry::target_class(target, registration).ok_or_else(|| {
                    self.error(ErrorKind::InvalidRequest, "missing child class declaration")
                })?;
            let (index, child) = children
                .clone()
                .enumerate()
                .find(|(index, child)| {
                    !used.as_slice()[*index]
                        && child.target().same_declaration(declared)
                        && std::ptr::eq(child.data.budget.identity(), self.budget.identity())
                })
                .ok_or_else(|| {
                    self.error(
                        ErrorKind::InvalidRequest,
                        "missing or conflicting child encoder target",
                    )
                })?;
            if self.target.external_objects.is_some()
                && member.element.base_version.is_some()
                && member.element.max_index[1] != child.target().checksum()
            {
                return Err(self.error(
                    ErrorKind::InvalidRequest,
                    "base declaration checksum differs from the child target",
                ));
            }
            let field = schema.field_named(member.name())?.ok_or_else(|| {
                self.error(ErrorKind::InvalidRequest, "missing child encoder input")
            })?;
            if field.shape() != Some(crate::Shape::Record)
                || !field.children().is_some_and(|fields| {
                    crate::value::compatible(fields, child.schema().fields(), 0)
                })
            {
                return Err(self.error(
                    ErrorKind::InvalidRequest,
                    "incompatible child encoder input",
                ));
            }
            bound_children.as_mut_slice()[required] = Some(PreparedChild {
                encoder: child.clone(),
                field,
            });
            used.as_mut_slice()[index] = true;
            required += 1;
        }
        if count != required {
            return Err(self.error(ErrorKind::InvalidRequest, "extra child encoder targets"));
        }
        Ok(bound_children)
    }

    fn collection_children<const N: usize>(
        &self,
        children: [PreparedChild; N],
    ) -> Result<BudgetArray<Option<PreparedChild>>, Error> {
        let mut result = BudgetArray::empty_slots(self.budget, N)?;
        for (slot, child) in result.as_mut_slice().iter_mut().zip(children) {
            *slot = Some(child);
        }
        Ok(result)
    }

    fn finish_bound<P: EncoderPlan + 'static>(
        &self,
        schema: Schema,
        framing: EncoderFraming,
        capabilities: EncoderCapabilities,
        body_capacity: usize,
        children: BudgetArray<Option<PreparedChild>>,
        plan: P,
    ) -> Result<PreparedEncoder, Error> {
        if !schema.has_budget(self.budget) {
            return Err(self.error(
                ErrorKind::InvalidHandle,
                "encoder input schema belongs to another owner",
            ));
        }
        let vector = crate::vector::VectorClass::named(self.target.name());
        let expected = if self.target.name() == b"TObject" {
            EncoderFraming::UncountedVersion
        } else if vector.is_some() || crate::StringEncoding::named(self.target.name()).is_some() {
            EncoderFraming::Unframed
        } else {
            EncoderFraming::Counted
        };
        if !capabilities.objectwise || expected != framing {
            return Err(self.error(
                ErrorKind::Unsupported,
                "incompatible encoder framing or capabilities",
            ));
        }
        let capacity = body_capacity
            .checked_add(match framing {
                EncoderFraming::Counted => 6,
                EncoderFraming::UncountedVersion => 2,
                EncoderFraming::Unframed => 0,
            })
            .filter(|&size| {
                let embedded_prefix = if vector.is_some() { 6 } else { 0 };
                size < 0x4000_0000 - embedded_prefix
            })
            .ok_or_else(|| {
                self.error(
                    ErrorKind::InvalidRequest,
                    "encoder capacity exceeds ROOT framing",
                )
            })?;
        let charge = self.budget.reserve(
            (std::mem::size_of::<P>()
                + std::mem::size_of::<PreparedData>()
                + 2 * std::mem::size_of::<usize>()) as u64,
        )?;
        let declaration_charge =
            self.budget
                .reserve(if let Some(objects) = self.target.external_objects {
                    (self.target.declaration.storage_bytes()
                        + std::mem::size_of::<ClassDeclaration>()
                        + std::mem::size_of_val(objects)
                        + objects
                            .iter()
                            .map(|object| object.member.len())
                            .sum::<usize>()) as u64
                } else {
                    0
                })?;
        Ok(PreparedEncoder {
            data: Rc::new(PreparedData {
                target: self.target,
                schema,
                framing,
                capabilities,
                capacity,
                vector,
                exact_string_size: false,
                entry_capacity: None,
                body: Box::new(plan),
                children,
                budget: self.budget.clone(),
                _scope: self.scope.clone(),
                _charge: charge,
                _declaration: declaration_charge,
            }),
        })
    }
    pub fn error(&self, kind: ErrorKind, context: &'static str) -> Error {
        annotate(
            Error::codec(kind, context),
            self.target,
            "prepare",
            self.budget,
        )
    }
}
type EntryCapacity = fn(&PreparedEncoder, RecordView<'_>) -> Result<usize, Error>;

struct PreparedData {
    target: TargetClass,
    schema: Schema,
    framing: EncoderFraming,
    capabilities: EncoderCapabilities,
    capacity: usize,
    vector: Option<crate::vector::VectorClass>,
    exact_string_size: bool,
    entry_capacity: Option<EntryCapacity>,
    body: Box<dyn EncoderPlan>,
    children: BudgetArray<Option<PreparedChild>>,
    budget: MemoryBudget,
    _scope: Rc<Reservation>,
    _charge: Reservation,
    _declaration: Reservation,
}
#[derive(Clone)]
struct PreparedChild {
    encoder: PreparedEncoder,
    field: FieldHandle,
}
/// An encoder bound to an exact output class, version and input schema.
#[derive(Clone)]
pub struct PreparedEncoder {
    data: Rc<PreparedData>,
}
impl PreparedEncoder {
    pub(crate) fn counted_tobject(&self) -> bool {
        self.data.framing == EncoderFraming::Counted && self.derives_from_tobject()
    }

    fn derives_from_tobject(&self) -> bool {
        self.target().name() == b"TObject"
            || self.target().members().any(|member| {
                member.element.base_version.is_some()
                    && self.data.children.as_slice().iter().flatten().any(|child| {
                        child.field.name() == member.name() && child.encoder.derives_from_tobject()
                    })
            })
    }

    pub(crate) fn extra_declarations(
        &self,
    ) -> Result<crate::resources::BudgetArray<Option<&'static ClassDeclaration>>, Error> {
        // Fixed declaration inventory for this qualified profile. Traverse
        // only external plans; built-in plans have exclusively built-in children.
        let capacity = if self.target().external_objects.is_some() {
            32
        } else {
            0
        };
        let mut list = crate::resources::BudgetArray::filled(&self.data.budget, capacity, None, 0)?;
        self.collect_declarations(list.as_mut_slice())?;
        Ok(list)
    }
    fn collect_declarations(
        &self,
        inventory: &mut [Option<&'static ClassDeclaration>],
    ) -> Result<(), Error> {
        if self.target().external_objects.is_none() {
            return Ok(());
        }
        let declaration = self.target().declaration;
        let existing = inventory.iter().flatten().find(|existing| {
            existing.name == declaration.name && existing.version == declaration.version
        });
        match existing {
            Some(existing) if !std::ptr::eq(*existing, declaration) => {
                return Err(Error::codec(
                    ErrorKind::InvalidRequest,
                    "conflicting output class declarations",
                ));
            }
            Some(_) => (),
            None => {
                let slot = inventory
                    .iter_mut()
                    .find(|slot| slot.is_none())
                    .ok_or_else(|| {
                        Error::codec(
                            ErrorKind::ResourceLimit,
                            "external declaration inventory limit",
                        )
                    })?;
                *slot = Some(declaration);
            }
        }
        // A shared dictionary does not imply the same frozen child plans.
        // Visit dependencies for each binding, even when its declaration is present.
        for child in self.data.children.as_slice().iter().flatten() {
            child.encoder.collect_declarations(inventory)?;
        }
        Ok(())
    }
    pub(crate) fn visit_streamer_declarations(
        &self,
        visit: &mut dyn FnMut(&'static ClassDeclaration) -> Result<(), Error>,
    ) -> Result<(), Error> {
        // Collection targets with compiled ROOT dictionaries use their
        // placeholders for encoder selection only.
        if !self.is_vector() && self.string_encoding().is_none() {
            visit(self.target().declaration)?;
        }
        for child in self.data.children.as_slice().iter().flatten() {
            // Ordinary TObject bases are described by their parent's base element.
            if child.encoder.target().name() != b"TObject" {
                child.encoder.visit_streamer_declarations(visit)?;
            }
        }
        Ok(())
    }

    pub fn target(&self) -> TargetClass {
        self.data.target
    }
    pub fn schema(&self) -> &Schema {
        &self.data.schema
    }
    pub fn capabilities(&self) -> EncoderCapabilities {
        self.data.capabilities
    }
    pub fn transport(&self) -> EncodeTransport {
        EncodeTransport::Objectwise
    }
    pub fn encoded_capacity(&self) -> usize {
        self.data.capacity
    }

    pub(crate) fn string_size(&self, length: usize) -> Option<usize> {
        self.data
            .exact_string_size
            .then(|| length + crate::strings::prefix(length).1)
    }

    pub(crate) fn record_string_size(&self, input: RecordView<'_>) -> Option<usize> {
        if !self.data.exact_string_size {
            return None;
        }
        let field = self.schema().single_bytes().expect("prepared string field");
        let length = input
            .rebind(self.schema())
            .bytes(&field)
            .expect("preflighted string")
            .len();
        self.string_size(length)
    }
    /// Maximum bytes this encoder writes through `EncodeContext::encode_child`.
    pub fn embedded_capacity(&self) -> usize {
        self.encoded_capacity() + if self.is_vector() { 6 } else { 0 }
    }
    /// The exact bound contained class when this plan writes a collection.
    pub fn element_target(&self) -> Option<TargetClass> {
        self.data
            .children
            .as_slice()
            .iter()
            .flatten()
            .find(|child| child.field.shape() == Some(crate::Shape::Sequence))
            .map(|child| child.encoder.target())
    }
    pub(crate) fn preflight(&self, input: RecordView<'_>) -> Result<(), Error> {
        self.data
            .body
            .preflight(input.rebind(self.schema()))
            .map_err(|error| annotate(error, self.target(), "input preflight", &self.data.budget))
    }
    pub(crate) fn run(&self, input: RecordView<'_>, bytes: &mut [u8]) -> Result<usize, Error> {
        self.run_inner(input, bytes)
            .map_err(|error| annotate(error, self.target(), "encode", &self.data.budget))
    }
    pub(crate) fn string_encoding(&self) -> Option<crate::StringEncoding> {
        crate::StringEncoding::named(self.target().name())
    }

    pub(crate) fn vector_profile(&self) -> Option<crate::vector::VectorProfile> {
        match self.data.vector {
            Some(crate::vector::VectorClass::Primitive(profile)) => Some(profile),
            _ => None,
        }
    }

    pub(crate) fn is_vector(&self) -> bool {
        self.data.vector.is_some()
    }

    pub(crate) fn run_vector_entry(
        &self,
        input: RecordView<'_>,
        bytes: &mut [u8],
    ) -> Result<usize, Error> {
        let (header, body) = bytes.split_at_mut_checked(6).ok_or_else(|| {
            annotate(
                Error::codec(ErrorKind::ResourceLimit, "vector frame capacity"),
                self.target(),
                "encode",
                &self.data.budget,
            )
        })?;
        let used = self.run(input, body)?;
        header[..4].copy_from_slice(&((used as u32 + 2) | 0x4000_0000).to_be_bytes());
        header[4..].copy_from_slice(&crate::vector::STREAMER_FRAME.to_be_bytes());
        Ok(6 + used)
    }
    fn run_inner(&self, input: RecordView<'_>, bytes: &mut [u8]) -> Result<usize, Error> {
        // Writer input binding and factory child checks establish compatibility
        // before the event loop. Reuse prepared handles over the same storage.
        let input = input.rebind(self.schema());
        let capacity = bytes.len().min(self.encoded_capacity());
        let mut context = EncodeContext {
            bytes: &mut bytes[..capacity],
            at: 0,
            prepared: self,
        };
        if self.data.framing == EncoderFraming::Counted {
            context.write_u32(0)?;
        }
        if self.data.framing != EncoderFraming::Unframed {
            context.write_bytes(&self.target().version().to_be_bytes())?;
        }
        self.data.body.encode(input, &mut context)?;
        if self.data.framing == EncoderFraming::Counted {
            let count = context.at as u32 - 4;
            context.bytes[..4].copy_from_slice(&(count | 0x40000000).to_be_bytes());
        }
        Ok(context.at)
    }
}
/// Bounded serialized output and owner-accounted workspace. No file access or
/// unbounded payload vector is exposed to custom encoders.
pub struct EncodeContext<'a> {
    bytes: &'a mut [u8],
    at: usize,
    prepared: &'a PreparedEncoder,
}
impl EncodeContext<'_> {
    pub fn target(&self) -> TargetClass {
        self.prepared.target()
    }
    fn take(&mut self, len: usize) -> Result<&mut [u8], Error> {
        let end = self
            .at
            .checked_add(len)
            .filter(|&end| end <= self.bytes.len())
            .ok_or_else(|| {
                Error::codec(
                    ErrorKind::ResourceLimit,
                    "encoder exceeded declared body capacity",
                )
            })?;
        let dest = &mut self.bytes[self.at..end];
        self.at = end;
        Ok(dest)
    }
    pub fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.take(bytes.len())?.copy_from_slice(bytes);
        Ok(())
    }
    pub fn write_u32(&mut self, value: u32) -> Result<(), Error> {
        self.write_bytes(&value.to_be_bytes())
    }
    pub fn write_f64(&mut self, value: f64) -> Result<(), Error> {
        self.write_bytes(&value.to_bits().to_be_bytes())
    }
    pub fn workspace(&self, bytes: usize) -> Result<BudgetBuffer, Error> {
        self.prepared
            .data
            .budget
            .allocate_at(bytes, "encoder workspace", self.at as u64)
    }
    pub fn reserve(&self, bytes: u64) -> Result<Reservation, Error> {
        self.prepared
            .data
            .budget
            .reserve_at(bytes, "encoder workspace reservation", self.at as u64)
    }
    pub fn encode_child(
        &mut self,
        child: &PreparedEncoder,
        field: &FieldHandle,
        input: RecordView<'_>,
    ) -> Result<(), Error> {
        self.check_child(child, field)?;
        self.run_child(child, field, input)
    }

    // Conventional plans have already matched each child to its field in
    // bind_children. External codecs must enter through encode_child.
    fn run_child(
        &mut self,
        child: &PreparedEncoder,
        field: &FieldHandle,
        input: RecordView<'_>,
    ) -> Result<(), Error> {
        let record = input.record(field)?;
        let bytes = &mut self.bytes[self.at..];
        self.at += if child.vector_profile().is_some() {
            child.run_vector_entry(record, bytes)?
        } else {
            child.run(record, bytes)?
        };
        Ok(())
    }
    fn check_child(&self, child: &PreparedEncoder, field: &FieldHandle) -> Result<(), Error> {
        let matches = self
            .prepared
            .data
            .children
            .as_slice()
            .iter()
            .flatten()
            .any(|declared| {
                declared.field.same(field) && Rc::ptr_eq(&declared.encoder.data, &child.data)
            });
        if !matches
            || !std::ptr::eq(
                self.prepared.data.budget.identity(),
                child.data.budget.identity(),
            )
        {
            return Err(Error::codec(
                ErrorKind::InvalidHandle,
                "nested encoder target or owner mismatch",
            ));
        }
        Ok(())
    }
}

struct Standard;
struct Physics {
    base: Option<PreparedEncoder>,
    momentum: Option<PreparedEncoder>,
    dimensions: u8,
    base_field: Option<FieldHandle>,
    momentum_field: Option<FieldHandle>,
    scalars: [Option<FieldHandle>; 3],
}
fn scalar_fields(schema: &Schema, names: &[&[u8]]) -> [Option<FieldHandle>; 3] {
    std::array::from_fn(|index| {
        names.get(index).map(|name| {
            schema
                .field_named(name)
                .expect("validated field names")
                .expect("declared scalar field")
        })
    })
}
impl EncoderFactory for Standard {
    fn prepare(&self, request: &EncodeRequest<'_>) -> Result<PreparedEncoder, Error> {
        let budget = request.memory_budget();
        let name = request.target().name();
        if name == b"TObject" {
            let schema = Schema::record(
                &budget,
                name,
                &[
                    RecordField {
                        name: b"fUniqueID",
                        value: FieldType::Primitive(PrimitiveType::U32),
                    },
                    RecordField {
                        name: b"fBits",
                        value: FieldType::Primitive(PrimitiveType::U32),
                    },
                ],
            )?;
            let scalars = scalar_fields(&schema, &[b"fUniqueID", b"fBits"]);
            return request.finish(
                schema,
                EncoderFraming::UncountedVersion,
                EncoderCapabilities::OBJECTWISE,
                8,
                &[],
                Physics {
                    base: None,
                    momentum: None,
                    dimensions: 0,
                    base_field: None,
                    momentum_field: None,
                    scalars,
                },
            );
        }
        let base = request.prepare_child(b"TObject", 1)?;
        if name == b"TVector3" {
            let schema = Schema::record(
                &budget,
                name,
                &[
                    RecordField {
                        name: b"TObject",
                        value: FieldType::Record(base.schema()),
                    },
                    RecordField {
                        name: b"fX",
                        value: FieldType::Primitive(PrimitiveType::F64),
                    },
                    RecordField {
                        name: b"fY",
                        value: FieldType::Primitive(PrimitiveType::F64),
                    },
                    RecordField {
                        name: b"fZ",
                        value: FieldType::Primitive(PrimitiveType::F64),
                    },
                ],
            )?;
            let capacity = base.encoded_capacity() + 24;
            let base_field = schema.field_named(b"TObject")?;
            let scalars = scalar_fields(&schema, &[b"fX", b"fY", b"fZ"]);
            return request.finish(
                schema,
                EncoderFraming::Counted,
                EncoderCapabilities::OBJECTWISE,
                capacity,
                std::slice::from_ref(&base),
                Physics {
                    base: Some(base.clone()),
                    momentum: None,
                    dimensions: 3,
                    base_field,
                    momentum_field: None,
                    scalars,
                },
            );
        }
        let momentum = request.prepare_child(b"TVector3", 3)?;
        let schema = Schema::record(
            &budget,
            name,
            &[
                RecordField {
                    name: b"TObject",
                    value: FieldType::Record(base.schema()),
                },
                RecordField {
                    name: b"fP",
                    value: FieldType::Record(momentum.schema()),
                },
                RecordField {
                    name: b"fE",
                    value: FieldType::Primitive(PrimitiveType::F64),
                },
            ],
        )?;
        let capacity = base.encoded_capacity() + momentum.encoded_capacity() + 8;
        let base_field = schema.field_named(b"TObject")?;
        let momentum_field = schema.field_named(b"fP")?;
        let scalars = scalar_fields(&schema, &[b"fE"]);
        request.finish(
            schema,
            EncoderFraming::Counted,
            EncoderCapabilities::OBJECTWISE,
            capacity,
            &[base.clone(), momentum.clone()],
            Physics {
                base: Some(base),
                momentum: Some(momentum),
                dimensions: 4,
                base_field,
                momentum_field,
                scalars,
            },
        )
    }
}
impl EncoderPlan for Physics {
    fn preflight(&self, input: RecordView<'_>) -> Result<(), Error> {
        if self.dimensions == 0 {
            let bits = input.u32(self.scalars[1].as_ref().expect("prepared bits field"))?;
            if bits & (1 << 4) != 0 {
                return Err(Error::codec(
                    ErrorKind::Unsupported,
                    "persistent TObject reference",
                ));
            }
        }
        if let Some(base) = &self.base {
            base.preflight(input.record(self.base_field.as_ref().expect("prepared base field"))?)?;
        }
        if let Some(momentum) = &self.momentum {
            momentum.preflight(
                input.record(
                    self.momentum_field
                        .as_ref()
                        .expect("prepared momentum field"),
                )?,
            )?;
        }
        Ok(())
    }
    fn encode(&self, input: RecordView<'_>, output: &mut EncodeContext<'_>) -> Result<(), Error> {
        if let Some(base) = &self.base {
            output.encode_child(
                base,
                self.base_field.as_ref().expect("prepared base field"),
                input,
            )?;
        }
        if let Some(momentum) = &self.momentum {
            output.encode_child(
                momentum,
                self.momentum_field
                    .as_ref()
                    .expect("prepared momentum field"),
                input,
            )?;
        }
        if self.dimensions == 0 {
            let id = input.u32(self.scalars[0].as_ref().expect("prepared ID field"))?;
            let bits = input.u32(self.scalars[1].as_ref().expect("prepared bits field"))?;
            if bits & (1 << 4) != 0 {
                return Err(Error::codec(
                    ErrorKind::Unsupported,
                    "persistent TObject reference",
                ));
            }
            output.write_u32(id)?;
            output.write_u32(bits)
        } else {
            for field in self.scalars.iter().flatten() {
                output.write_f64(input.f64(field)?)?;
            }
            Ok(())
        }
    }
}
