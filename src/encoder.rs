use crate::writer::metadata;
use crate::{
    BudgetBuffer, Error, ErrorKind, FieldHandle, FieldType, MemoryBudget, PrimitiveType,
    RecordField, RecordView, RegistrationPolicy, Reservation, Schema,
};
use std::rc::Rc;
mod clones;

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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncoderFraming {
    Counted,
    UncountedVersion,
}

/// Caller-selected exact class/version/layout. No newest-version inference.
#[derive(Clone, Copy)]
pub struct EncodeTarget<'a> {
    pub name: &'a [u8],
    pub version: u16,
    pub transport: EncodeTransport,
}
impl<'a> EncodeTarget<'a> {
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
    pub fn name(&self) -> &'static [u8] {
        self.declaration.name
    }
    pub fn version(&self) -> u16 {
        self.declaration.version as u16
    }
    pub fn checksum(&self) -> u32 {
        self.declaration.checksum
    }
    pub fn members(&self) -> impl ExactSizeIterator<Item = TargetMember> {
        self.declaration
            .elements
            .iter()
            .map(|element| TargetMember { element })
    }
}
/// Source-style metadata describes the declared class, not arbitrary custom
/// codec bytes. The selected encoder remains responsible for that wire body.
pub struct TargetMember {
    element: &'static metadata::Element,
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
        let name = if self.element.base_version.is_some() {
            self.element.name
        } else {
            self.element.type_name
        };
        let version = self
            .element
            .base_version
            .map(|v| v as u16)
            .or_else(|| (name == b"TVector3").then_some(3))?;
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
struct Registration {
    name: Vec<u8>,
    version: u16,
    factory: Rc<dyn EncoderFactory>,
}
/// Caller-owned configuration; frozen plans do not consult it during writes.
pub struct EncoderRegistry {
    entries: Vec<Registration>,
}
impl EncoderRegistry {
    pub fn empty() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
    pub fn standard() -> Self {
        let mut registry = Self::empty();
        for (name, version) in [
            (b"TObject".as_slice(), 1),
            (b"TVector3", 3),
            (b"TLorentzVector", 4),
        ] {
            registry.entries.push(Registration {
                name: name.to_vec(),
                version,
                factory: Rc::new(Standard),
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
        } else {
            self.entries.push(Registration {
                name: name.to_vec(),
                version,
                factory,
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
        let declaration = metadata::declaration(target.name, target.version)
            .filter(|class| {
                [
                    b"TObject".as_slice(),
                    b"TVector3",
                    b"TLorentzVector",
                    b"TClonesArray",
                ]
                .contains(&class.name)
            })
            .ok_or_else(|| {
                Error::codec(
                    ErrorKind::Unsupported,
                    "output class/version has no qualified declaration",
                )
            })?;
        let request = EncodeRequest {
            target: TargetClass { declaration },
            registry: self,
            budget,
            scope,
            depth,
        };
        let registration = self
            .entries
            .iter()
            .find(|e| e.name == target.name && e.version == target.version)
            .ok_or_else(|| {
                request.error(ErrorKind::Unsupported, "no exact encoder registration")
            })?;
        let plan = registration
            .factory
            .prepare(&request)
            .map_err(|error| annotate(error, request.target, "prepare", budget))?;
        if !std::ptr::eq(plan.data.budget.identity(), budget.identity())
            || !std::ptr::eq(plan.data.target.declaration, declaration)
        {
            return Err(request.error(
                ErrorKind::InvalidHandle,
                "encoder factory substituted a foreign target or owner",
            ));
        }
        Ok(plan)
    }
}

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
        if self.target.name() == b"TClonesArray" {
            return Err(self.error(
                ErrorKind::Unsupported,
                "collection encoding requires a bound element target",
            ));
        }
        let mut required = 0;
        // The qualified inventory has at most two direct dependencies.
        let mut bound_children = [None, None];
        for member in self.target.members() {
            let Some(target) = member.child_target() else {
                continue;
            };
            let child = children
                .iter()
                .find(|child| {
                    child.target().name() == target.name
                        && child.target().version() == target.version
                        && std::ptr::eq(child.data.budget.identity(), self.budget.identity())
                })
                .ok_or_else(|| {
                    self.error(
                        ErrorKind::InvalidRequest,
                        "missing or conflicting child encoder target",
                    )
                })?;
            let field = schema.field_named(member.name())?.ok_or_else(|| {
                self.error(ErrorKind::InvalidRequest, "missing child encoder input")
            })?;
            if required >= bound_children.len()
                || field.shape() != Some(crate::Shape::Record)
                || !field.children().is_some_and(|fields| {
                    crate::value::compatible(fields, child.schema().fields(), 0)
                })
            {
                return Err(self.error(
                    ErrorKind::InvalidRequest,
                    "incompatible child encoder input",
                ));
            }
            bound_children[required] = Some(PreparedChild {
                encoder: child.clone(),
                field,
            });
            required += 1;
        }
        if children.len() != required || children.len() > 2 {
            return Err(self.error(ErrorKind::InvalidRequest, "extra child encoder targets"));
        }
        self.finish_bound(
            schema,
            framing,
            capabilities,
            body_capacity,
            bound_children,
            plan,
        )
    }
    fn finish_bound<P: EncoderPlan + 'static>(
        &self,
        schema: Schema,
        framing: EncoderFraming,
        capabilities: EncoderCapabilities,
        body_capacity: usize,
        children: [Option<PreparedChild>; 2],
        plan: P,
    ) -> Result<PreparedEncoder, Error> {
        if !schema.has_budget(self.budget) {
            return Err(self.error(
                ErrorKind::InvalidHandle,
                "encoder input schema belongs to another owner",
            ));
        }
        if !capabilities.objectwise
            || (self.target.name() == b"TObject") != (framing == EncoderFraming::UncountedVersion)
        {
            return Err(self.error(
                ErrorKind::Unsupported,
                "incompatible encoder framing or capabilities",
            ));
        }
        let capacity = body_capacity
            .checked_add(if framing == EncoderFraming::Counted {
                6
            } else {
                2
            })
            .filter(|&size| size < 0x40000000)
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
        Ok(PreparedEncoder {
            data: Rc::new(PreparedData {
                target: self.target,
                schema,
                framing,
                capabilities,
                capacity,
                body: Box::new(plan),
                children,
                budget: self.budget.clone(),
                _scope: self.scope.clone(),
                _charge: charge,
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
struct PreparedData {
    target: TargetClass,
    schema: Schema,
    framing: EncoderFraming,
    capabilities: EncoderCapabilities,
    capacity: usize,
    body: Box<dyn EncoderPlan>,
    children: [Option<PreparedChild>; 2],
    budget: MemoryBudget,
    _scope: Rc<Reservation>,
    _charge: Reservation,
}
#[derive(Clone)]
struct PreparedChild {
    encoder: PreparedEncoder,
    field: FieldHandle,
}
#[derive(Clone)]
pub struct PreparedEncoder {
    data: Rc<PreparedData>,
}
impl PreparedEncoder {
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
    /// The exact bound contained class when this plan writes a collection.
    pub fn element_target(&self) -> Option<TargetClass> {
        self.data
            .children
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
        context.write_bytes(&self.target().version().to_be_bytes())?;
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
    pub fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let end = self
            .at
            .checked_add(bytes.len())
            .filter(|&end| end <= self.bytes.len())
            .ok_or_else(|| {
                Error::codec(
                    ErrorKind::ResourceLimit,
                    "encoder exceeded declared body capacity",
                )
            })?;
        self.bytes[self.at..end].copy_from_slice(bytes);
        self.at = end;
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
        self.at += child.run(input.record(field)?, &mut self.bytes[self.at..])?;
        Ok(())
    }
    fn check_child(&self, child: &PreparedEncoder, field: &FieldHandle) -> Result<(), Error> {
        let matches = self
            .prepared
            .data
            .children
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
