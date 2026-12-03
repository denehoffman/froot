mod catalog;
pub(crate) mod clones;
mod conventional;
use crate::io::ByteSource;
use crate::wire::Wire;
use crate::{
    BudgetBuffer, Error, ErrorKind, FieldType, KeyCatalog, KeyDescriptor, LoadedObject,
    MemoryBudget, PrimitiveType, RecordBuilder, RecordField, Reservation, RootFile, ScalarValue,
    Schema,
};
pub use catalog::{SourceBasis, SourceCatalog, SourceClass, SourceCounter, SourceMember};
use std::rc::Rc;

/// Only objectwise transport is qualified by this slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeTransport {
    Objectwise,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecoderFraming {
    Counted,
    UncountedVersion,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistrationPolicy {
    RejectConflict,
    Replace,
}
/// Whether unfamiliar classes can use admitted ordinary StreamerInfo layouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetadataPolicy {
    Automatic,
    Strict,
}
/// The source of an executable decoding plan, distinct from catalog evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecoderInterpretation {
    Registered,
    Conventional,
}

/// Decoder selection configuration is caller-owned. Prepared plans retain
/// concrete interpretation and never consult this registry during execution.
pub struct DecoderRegistry {
    entries: Vec<Registration>,
    custom_only: Vec<Vec<u8>>,
    metadata_policy: MetadataPolicy,
    approved: Vec<(Vec<u8>, u16, u32)>,
}
struct Registration {
    name: Vec<u8>,
    version: u16,
    factory: Rc<dyn DecoderFactory>,
    collection_header: bool,
}
impl DecoderRegistry {
    pub fn empty() -> Self {
        Self {
            entries: Vec::new(),
            custom_only: Vec::new(),
            metadata_policy: MetadataPolicy::Strict,
            approved: Vec::new(),
        }
    }
    pub fn standard() -> Self {
        let mut registry = Self::empty();
        registry.metadata_policy = MetadataPolicy::Automatic;
        for (name, version) in [
            (b"TLorentzVector".as_slice(), 4),
            (b"TVector3", 3),
            (b"TObject", 1),
        ] {
            registry.entries.push(Registration {
                name: name.to_vec(),
                version,
                factory: Rc::new(Standard),
                collection_header: false,
            });
        }
        registry.entries.push(Registration {
            name: b"TClonesArray".to_vec(),
            version: 4,
            factory: Rc::new(clones::Clones),
            collection_header: true,
        });
        registry
    }
    pub fn register(
        &mut self,
        name: &[u8],
        version: u16,
        factory: Rc<dyn DecoderFactory>,
        policy: RegistrationPolicy,
    ) -> Result<(), Error> {
        if name.is_empty() || name.contains(&0) {
            return Err(Error::new(
                ErrorKind::Configuration,
                "invalid decoder class name",
                0,
                0,
            ));
        }
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.name == name && e.version == version)
        {
            if policy == RegistrationPolicy::RejectConflict {
                return Err(Error::new(
                    ErrorKind::Configuration,
                    "conflicting decoder registration",
                    0,
                    0,
                ));
            }
            entry.factory = factory;
            entry.collection_header = false;
        } else {
            self.entries.push(Registration {
                name: name.to_vec(),
                version,
                factory,
                collection_header: false,
            });
        }
        Ok(())
    }
    /// Require exact registered decoding for every representation of this
    /// class, including versions for which no factory is installed.
    pub fn require_registration(&mut self, name: &[u8]) -> Result<(), Error> {
        if name.is_empty() || name.contains(&0) {
            return Err(Error::codec(
                ErrorKind::Configuration,
                "invalid custom-only class name",
            ));
        }
        if !self.requires_registration(name) {
            self.custom_only.push(name.to_vec());
        }
        Ok(())
    }
    pub fn requires_registration(&self, name: &[u8]) -> bool {
        matches!(
            name,
            b"TObject" | b"TVector3" | b"TLorentzVector" | b"TClonesArray"
        ) || self.custom_only.iter().any(|class| class == name)
    }
    pub fn set_metadata_policy(&mut self, policy: MetadataPolicy) {
        self.metadata_policy = policy;
    }
    /// Approve one exact StreamerInfo representation in strict mode. The
    /// caller accepts the conventional encoding premise for this class.
    pub fn approve_conventional(
        &mut self,
        name: &[u8],
        version: u16,
        checksum: u32,
    ) -> Result<(), Error> {
        if name.is_empty() || name.contains(&0) || !(1..0x4000).contains(&version) {
            return Err(Error::codec(
                ErrorKind::Configuration,
                "invalid conventional class approval",
            ));
        }
        if !self
            .approved
            .iter()
            .any(|(n, v, c)| n == name && *v == version && *c == checksum)
        {
            self.approved.push((name.to_vec(), version, checksum));
        }
        Ok(())
    }
    // Built-in collection evidence belongs to the selected registration.
    // Replacements choose their own header and preparation requirements.
    pub(crate) fn needs_collection_header(&self, name: &[u8], version: u16) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.name == name && entry.version == version && entry.collection_header)
    }
    pub(crate) fn prepare(
        &self,
        source: SourceClass,
        budget: &MemoryBudget,
        depth: usize,
    ) -> Result<PreparedDecoder, Error> {
        self.prepare_with_element(source, budget, depth, None)
    }
    pub(crate) fn prepare_with_element(
        &self,
        source: SourceClass,
        budget: &MemoryBudget,
        depth: usize,
        element: Option<SourceClass>,
    ) -> Result<PreparedDecoder, Error> {
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.name == source.name() && entry.version == source.version());
        let request = DecodeRequest {
            source,
            registry: self,
            budget,
            depth,
            element,
            interpretation: if entry.is_some() {
                DecoderInterpretation::Registered
            } else {
                DecoderInterpretation::Conventional
            },
        };
        if depth > 64 {
            return Err(request.error(
                ErrorKind::Unsupported,
                "recursive or too-deep decoder dependency",
            ));
        }
        let prepared = if let Some(entry) = entry {
            entry.factory.prepare(&request)
        } else {
            let class = request.source();
            if self.requires_registration(class.name()) {
                return Err(request.error(
                    ErrorKind::Unsupported,
                    "no exact decoder for custom-only class",
                ));
            }
            if self.metadata_policy == MetadataPolicy::Strict
                && !self.approved.iter().any(|(name, version, checksum)| {
                    name == class.name()
                        && *version == class.version()
                        && Some(*checksum) == class.checksum()
                })
            {
                return Err(request.error(
                    ErrorKind::Unsupported,
                    "unapproved conventional class in strict mode",
                ));
            }
            conventional::prepare(&request)
        }
        .map_err(|e| annotate(e, &request.source, None, "prepare", budget))?;
        if !std::ptr::eq(prepared.data.budget.identity(), budget.identity())
            || !prepared.source_class().same_definition(&request.source)
            || prepared.interpretation() != request.interpretation
        {
            return Err(request.error(
                ErrorKind::InvalidHandle,
                "factory returned a foreign source representation or owner",
            ));
        }
        Ok(prepared)
    }
}
impl Default for DecoderRegistry {
    fn default() -> Self {
        Self::standard()
    }
}

pub trait DecoderFactory {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error>;
}
/// A codec appends logical values through checked construction. Mutable cursor
/// and workspace state belongs to the execution context, not this frozen plan.
pub trait DecoderPlan {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error>;
}
pub struct DecodeRequest<'a> {
    source: SourceClass,
    registry: &'a DecoderRegistry,
    budget: &'a MemoryBudget,
    depth: usize,
    element: Option<SourceClass>,
    interpretation: DecoderInterpretation,
}
impl DecodeRequest<'_> {
    /// Actual contained-class evidence from an available collection header.
    /// Empty datasets may have no such evidence; no default is invented.
    pub fn element_class(&self) -> Option<&SourceClass> {
        self.element.as_ref()
    }
    pub fn source(&self) -> &SourceClass {
        &self.source
    }
    pub fn memory_budget(&self) -> MemoryBudget {
        self.budget.clone()
    }
    pub fn prepare_child(
        &self,
        name: &[u8],
        version: Option<u16>,
    ) -> Result<PreparedDecoder, Error> {
        let source = self.source.catalog().resolve(name, version)?;
        self.registry.prepare(source, self.budget, self.depth + 1)
    }
    /// Charges the concrete plan allocation and its control storage before
    /// boxing. Cooperating plans retain reservations for additional allocations.
    pub fn finish<P: DecoderPlan + 'static>(
        &self,
        schema: Schema,
        framing: DecoderFraming,
        plan: P,
    ) -> Result<PreparedDecoder, Error> {
        if !schema.has_budget(self.budget) {
            return Err(self.error(
                ErrorKind::InvalidHandle,
                "decoder output schema belongs to another owner",
            ));
        }
        let charge = self.budget.reserve(
            (std::mem::size_of::<P>()
                + std::mem::size_of::<PreparedData>()
                + 2 * std::mem::size_of::<usize>()) as u64,
        )?;
        Ok(PreparedDecoder {
            data: Rc::new(PreparedData {
                source: self.source.clone(),
                schema,
                framing,
                interpretation: self.interpretation,
                body: Box::new(plan),
                budget: self.budget.clone(),
                _charge: charge,
            }),
        })
    }
    pub fn error(&self, kind: ErrorKind, context: &'static str) -> Error {
        annotate(
            Error::codec(kind, context),
            &self.source,
            None,
            "prepare",
            self.budget,
        )
    }
}
struct PreparedData {
    source: SourceClass,
    schema: Schema,
    framing: DecoderFraming,
    interpretation: DecoderInterpretation,
    body: Box<dyn DecoderPlan>,
    budget: MemoryBudget,
    _charge: Reservation,
}
#[derive(Clone)]
pub struct PreparedDecoder {
    data: Rc<PreparedData>,
}
impl PreparedDecoder {
    pub fn interpretation(&self) -> DecoderInterpretation {
        self.data.interpretation
    }
    pub fn source_class(&self) -> &SourceClass {
        &self.data.source
    }
    pub fn schema(&self) -> &Schema {
        &self.data.schema
    }
    pub fn transport(&self) -> DecodeTransport {
        DecodeTransport::Objectwise
    }
    pub(crate) fn run(
        &self,
        input: &mut Wire<'_>,
        output: &mut RecordBuilder<'_>,
        key_offset: Option<u64>,
    ) -> Result<(), Error> {
        let result = (|| match self.data.framing {
            DecoderFraming::Counted => {
                let (version, body) = input.frame_any()?;
                if version != self.source_class().version() {
                    let mut error = annotate(
                        input.unsupported("nested source version differs from prepared decoder"),
                        self.source_class(),
                        key_offset,
                        "decode",
                        &self.data.budget,
                    );
                    error.object_context_mut().unwrap().observed_version = Some(version);
                    return Err(error);
                }
                let mut context = DecodeContext {
                    wire: body,
                    prepared: self,
                    key_offset,
                };
                self.data.body.decode(&mut context, output)?;
                context.wire.finish()
            }
            DecoderFraming::UncountedVersion => {
                let version = input.u16()?;
                if version != self.source_class().version() {
                    let mut error = annotate(
                        input.unsupported("uncounted source version differs from prepared decoder"),
                        self.source_class(),
                        key_offset,
                        "decode",
                        &self.data.budget,
                    );
                    error.object_context_mut().unwrap().observed_version = Some(version);
                    return Err(error);
                }
                let mut context = DecodeContext {
                    wire: input.clone(),
                    prepared: self,
                    key_offset,
                };
                self.data.body.decode(&mut context, output)?;
                input.at = context.wire.at;
                Ok(())
            }
        })();
        result.map_err(|e| {
            annotate(
                e,
                self.source_class(),
                key_offset,
                "decode",
                &self.data.budget,
            )
        })
    }
}
/// Bounded serialized input and owner-accounted workspace. It cannot traverse
/// a file or fetch data on behalf of a later loaded view.
pub struct DecodeContext<'a> {
    wire: Wire<'a>,
    prepared: &'a PreparedDecoder,
    key_offset: Option<u64>,
}
impl DecodeContext<'_> {
    pub fn bind_sequence<'a, 'storage>(
        &self,
        child: &'a PreparedDecoder,
        output: &'a mut crate::SequenceBuilder<'storage>,
    ) -> Result<SequenceDecoder<'a, 'storage>, Error> {
        if !std::ptr::eq(
            self.prepared.data.budget.identity(),
            child.data.budget.identity(),
        ) {
            return Err(self.error(
                ErrorKind::InvalidHandle,
                "sequence decoder belongs to another owner",
            ));
        }
        if !output.compatible(child.schema()) {
            return Err(self.error(
                ErrorKind::InvalidRequest,
                "sequence element schema mismatch",
            ));
        }
        output.source(child.source_class())?;
        Ok(SequenceDecoder { child, output })
    }
    pub fn source_class(&self) -> &SourceClass {
        self.prepared.source_class()
    }
    pub fn read_bytes(&mut self, bytes: usize) -> Result<&[u8], Error> {
        self.wire.take(bytes)
    }
    pub fn read_u32(&mut self) -> Result<u32, Error> {
        self.wire.u32()
    }
    pub fn read_f64(&mut self) -> Result<f64, Error> {
        Ok(f64::from_bits(self.wire.u64()?))
    }
    pub fn workspace(&self, bytes: usize) -> Result<BudgetBuffer, Error> {
        self.prepared.data.budget.allocate_at(
            bytes,
            "decoder workspace",
            self.wire.origin() + self.wire.at as u64,
        )
    }
    pub fn reserve(&self, bytes: u64) -> Result<Reservation, Error> {
        self.prepared.data.budget.reserve_at(
            bytes,
            "decoder workspace reservation",
            self.wire.origin() + self.wire.at as u64,
        )
    }
    pub fn decode_child(
        &mut self,
        child: &PreparedDecoder,
        field: &[u8],
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        if !std::ptr::eq(
            self.prepared.data.budget.identity(),
            child.data.budget.identity(),
        ) {
            return Err(self.error(
                ErrorKind::InvalidHandle,
                "nested decoder belongs to another file owner",
            ));
        }
        let mut builder = output.record(field)?;
        if !builder.compatible(child.schema()) {
            return Err(self.error(
                ErrorKind::InvalidRequest,
                "nested decoder output schema mismatch",
            ));
        }
        child.run(&mut self.wire, &mut builder, self.key_offset)
    }
    pub fn error(&self, kind: ErrorKind, context: &'static str) -> Error {
        self.wire.error(kind, context)
    }
}
/// A contained decoder bound once to checked sequence output. Its child frames
/// remain independent; no process-global reference or class map is introduced.
pub struct SequenceDecoder<'a, 'storage> {
    child: &'a PreparedDecoder,
    output: &'a mut crate::SequenceBuilder<'storage>,
}
impl SequenceDecoder<'_, '_> {
    pub fn absent(&mut self, index: usize) -> Result<(), Error> {
        self.output.absent(index).map_err(|mut error| {
            error.set_element_index(index);
            error
        })
    }
    pub fn decode(&mut self, input: &mut DecodeContext<'_>, index: usize) -> Result<(), Error> {
        if !std::ptr::eq(
            input.prepared.data.budget.identity(),
            self.child.data.budget.identity(),
        ) {
            return Err(input.error(
                ErrorKind::InvalidHandle,
                "sequence input belongs to another owner",
            ));
        }
        let mut builder = self.output.element(index)?;
        let result = self
            .child
            .run(&mut input.wire, &mut builder, input.key_offset)
            .and_then(|()| self.output.validate_element(index));
        result.map_err(|error| {
            let mut error = annotate(
                error,
                self.child.source_class(),
                input.key_offset,
                "sequence element",
                &self.child.data.budget,
            );
            error.set_element_index(index);
            error
        })
    }
}

/// Retained source/interpretation context for preparation and decode failures.
#[derive(Debug, Clone)]
pub struct SourceIdentity {
    name: [u8; 256],
    len: usize,
    pub name_truncated: bool,
    pub version: Option<u16>,
    pub checksum: Option<u32>,
    pub basis: Option<SourceBasis>,
}
impl SourceIdentity {
    pub fn name(&self) -> &[u8] {
        &self.name[..self.len]
    }
    fn new(source: &SourceClass) -> Self {
        let len = source.name().len().min(256);
        let mut name = [0; 256];
        name[..len].copy_from_slice(&source.name()[..len]);
        Self {
            name,
            len,
            name_truncated: len != source.name().len(),
            version: Some(source.version()),
            checksum: source.checksum(),
            basis: Some(source.basis()),
        }
    }
}
#[derive(Debug, Clone)]
pub struct ObjectContext {
    pub source: SourceIdentity,
    pub key_offset: Option<u64>,
    pub transport: DecodeTransport,
    pub stage: &'static str,
    pub accounting: crate::Accounting,
    pub observed_version: Option<u16>,
}
pub(crate) fn annotate(
    mut error: Error,
    source: &SourceClass,
    key_offset: Option<u64>,
    stage: &'static str,
    budget: &MemoryBudget,
) -> Error {
    if let Some(context) = error.object_context_mut() {
        if context.key_offset.is_none() {
            context.key_offset = key_offset;
        }
    } else {
        error.set_object_context(ObjectContext {
            source: SourceIdentity::new(source),
            key_offset,
            transport: DecodeTransport::Objectwise,
            stage,
            accounting: budget.snapshot(),
            observed_version: None,
        });
    }
    error
}
/// Owned, catalog-backed object interpretation with a checked source key.
pub struct ObjectPlan {
    decoder: PreparedDecoder,
    keys: KeyCatalog,
    key_offset: u64,
    _charge: Reservation,
}
impl ObjectPlan {
    pub fn interpretation(&self) -> DecoderInterpretation {
        self.decoder.interpretation()
    }
    pub fn schema(&self) -> &Schema {
        self.decoder.schema()
    }
    pub fn source_class(&self) -> &SourceClass {
        self.decoder.source_class()
    }
    pub fn catalog(&self) -> &SourceCatalog {
        self.source_class().catalog()
    }
    pub fn transport(&self) -> DecodeTransport {
        self.decoder.transport()
    }
}
impl<S: ByteSource> RootFile<S> {
    pub fn prepare_object(
        &self,
        key: &KeyDescriptor<'_>,
        registry: &DecoderRegistry,
    ) -> Result<ObjectPlan, Error> {
        let mut observed_version = None;
        let result = (|| {
            let bytes = self.payload(key, key.class_name())?;
            let origin = key.offset() + key.key_bytes() as u64;
            let mut wire = Wire::new(bytes.as_slice(), origin);
            let (version, _) = wire.frame_any()?;
            observed_version = Some(version);
            let selector = if registry.needs_collection_header(key.class_name(), version) {
                clones::selector(
                    key.class_name(),
                    &Wire::new(bytes.as_slice(), origin),
                    &self.memory_budget(),
                )?
            } else {
                None
            };
            drop(bytes);
            let (catalog_bytes, key_bytes, origin) = self.streamer_info()?;
            let catalog = SourceCatalog::parse(catalog_bytes, key_bytes, origin)?;
            let source = catalog.resolve(key.class_name(), Some(version))?;
            let budget = self.memory_budget();
            let element = selector
                .as_ref()
                .map(|selector| catalog.resolve(selector.name.as_slice(), Some(selector.version)))
                .transpose()?;
            let decoder = registry.prepare_with_element(source, &budget, 0, element)?;
            let charge = budget.reserve(std::mem::size_of::<ObjectPlan>() as u64)?;
            Ok(ObjectPlan {
                decoder,
                keys: self.key_catalog(),
                key_offset: key.offset(),
                _charge: charge,
            })
        })();
        result.map_err(|mut error: Error| {
            if let Some(context) = error.object_context_mut() {
                context.key_offset = Some(key.offset());
            } else {
                let len = key.class_name().len().min(256);
                let mut name = [0; 256];
                name[..len].copy_from_slice(&key.class_name()[..len]);
                error.set_object_context(ObjectContext {
                    source: SourceIdentity {
                        name,
                        len,
                        name_truncated: len != key.class_name().len(),
                        version: observed_version,
                        checksum: None,
                        basis: None,
                    },
                    key_offset: Some(key.offset()),
                    transport: DecodeTransport::Objectwise,
                    stage: "prepare",
                    accounting: self.accounting(),
                    observed_version,
                });
            }
            error
        })
    }
    pub fn load_object(&self, plan: &ObjectPlan) -> Result<LoadedObject, Error> {
        if !std::ptr::eq(
            self.memory_budget().identity(),
            plan.decoder.data.budget.identity(),
        ) {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "object plan belongs to another file owner",
                plan.key_offset,
                0,
            ));
        }
        let result = (|| {
            let key = plan
                .keys
                .keys()
                .find_map(|key| key.ok().filter(|key| key.offset() == plan.key_offset))
                .ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidHandle,
                        "object plan key is unavailable",
                        plan.key_offset,
                        0,
                    )
                })?;
            let bytes = self.payload(&key, key.class_name())?;
            let budget = self.memory_budget();
            let charge = budget.reserve(LoadedObject::control_bytes())?;
            let mut slots = crate::value::slots(&budget, plan.schema())?;
            let mut builder = RecordBuilder::new(plan.schema(), &mut slots);
            let mut input = Wire::new(bytes.as_slice(), key.offset() + key.key_bytes() as u64);
            plan.decoder
                .run(&mut input, &mut builder, Some(key.offset()))?;
            input.finish()?;
            crate::value::validate(&mut slots)?;
            Ok(LoadedObject::new(
                plan.schema().clone(),
                plan.source_class().clone(),
                slots,
                charge,
            ))
        })();
        result.map_err(|e| {
            annotate(
                e,
                plan.source_class(),
                Some(plan.key_offset),
                "load",
                &self.memory_budget(),
            )
        })
    }
}

struct Standard;
struct Physics {
    base: Option<PreparedDecoder>,
    momentum: Option<PreparedDecoder>,
    dimensions: usize,
}
impl DecoderFactory for Standard {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        let source = request.source();
        let budget = request.memory_budget();
        if source.name() == b"TObject" {
            if source.checksum().is_some_and(|c| c != 0x901bc02d) {
                return Err(
                    request.error(ErrorKind::Unsupported, "unqualified TObject base checksum")
                );
            }
            let schema = Schema::record(
                &budget,
                b"TObject",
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
            return request.finish(
                schema,
                DecoderFraming::UncountedVersion,
                Physics {
                    base: None,
                    momentum: None,
                    dimensions: 0,
                },
            );
        }
        let (checksum, dimensions) = match source.name() {
            b"TLorentzVector" => (0xe3dec1a1, 4),
            b"TVector3" => (0xabb6be1e, 3),
            _ => return Err(request.error(ErrorKind::Unsupported, "standard physics class")),
        };
        if source.checksum() != Some(checksum) {
            return Err(request.error(
                ErrorKind::Unsupported,
                "physics source checksum is not qualified",
            ));
        }
        let mut members = source.members();
        let base = members
            .next()
            .filter(|m| m.name == b"TObject" && m.type_code == 66 && m.base_version == Some(1))
            .ok_or_else(|| request.error(ErrorKind::Unsupported, "physics base declaration"))?;
        let base = request.prepare_child(base.name, base.base_version)?;
        let momentum = if dimensions == 4 {
            let member = members
                .next()
                .filter(|m| m.name == b"fP" && m.type_name == b"TVector3" && m.type_code == 61)
                .ok_or_else(|| {
                    request.error(ErrorKind::Unsupported, "physics momentum declaration")
                })?;
            Some(request.prepare_child(member.type_name, None)?)
        } else {
            None
        };
        let scalar_names: &[&[u8]] = if dimensions == 4 {
            &[b"fE"]
        } else {
            &[b"fX", b"fY", b"fZ"]
        };
        for name in scalar_names {
            if !members.next().is_some_and(|m| {
                m.name == *name
                    && m.type_name == b"double"
                    && m.type_code == 8
                    && m.array_dim == 0
                    && m.array_len == 0
            }) {
                return Err(request.error(ErrorKind::Unsupported, "physics scalar declaration"));
            }
        }
        if members.next().is_some() {
            return Err(request.error(ErrorKind::Unsupported, "extra physics source members"));
        }
        let schema = if let Some(momentum) = &momentum {
            Schema::record(
                &budget,
                source.name(),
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
            )?
        } else {
            Schema::record(
                &budget,
                source.name(),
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
            )?
        };
        request.finish(
            schema,
            DecoderFraming::Counted,
            Physics {
                base: Some(base),
                momentum,
                dimensions,
            },
        )
    }
}
impl DecoderPlan for Physics {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        if let Some(base) = &self.base {
            input.decode_child(base, b"TObject", output)?;
        }
        if let Some(momentum) = &self.momentum {
            input.decode_child(momentum, b"fP", output)?;
        }
        match self.dimensions {
            0 => {
                let id = input.read_u32()?;
                let bits = input.read_u32()?;
                if bits & (1 << 4) != 0 {
                    return Err(input.error(ErrorKind::Unsupported, "persistent TObject reference"));
                }
                output.set(b"fUniqueID", ScalarValue::U32(id))?;
                output.set(b"fBits", ScalarValue::U32(bits))?;
            }
            3 => {
                for name in [b"fX", b"fY", b"fZ"] {
                    output.set(name, ScalarValue::F64(input.read_f64()?))?;
                }
            }
            4 => output.set(b"fE", ScalarValue::F64(input.read_f64()?))?,
            _ => unreachable!(),
        }
        Ok(())
    }
}
