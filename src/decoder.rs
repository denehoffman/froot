mod catalog;
pub(crate) mod clones;
mod conventional;
mod memberwise;
mod metadata_objects;
pub(crate) use metadata_objects::metadata_name_field;
mod strings;
mod vector;
use crate::io::ByteSource;
use crate::wire::Wire;
use crate::{
    BudgetBuffer, Error, ErrorKind, FieldType, KeyCatalog, KeyDescriptor, LoadedObject,
    MemoryBudget, PrimitiveType, RecordBuilder, RecordField, Reservation, RootFile, ScalarValue,
    Schema,
};
pub use catalog::{SourceBasis, SourceCatalog, SourceClass, SourceCounter, SourceMember};
pub use memberwise::{
    DenseSequenceBuilder, MemberwiseBlock, MemberwiseDecodeContext, MemberwiseDecodeRequest,
    MemberwiseDecoderFactory, MemberwiseDecoderPlan, PreparedMemberwiseDecoder,
};
use std::rc::Rc;

/// How the stored representation groups the members of each object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeTransport {
    /// Records serialized one object at a time.
    Objectwise,
    /// Dense collection actions serialized one group of members at a time.
    Memberwise,
    /// Dataset branches holding separate stored members and their dependencies.
    Split,
}
/// The byte count and version framing expected by a decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecoderFraming {
    Counted,
    UncountedVersion,
    /// A body without a class-version prefix.
    Unframed,
}
/// How a registry handles a second registration for the same class and version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistrationPolicy {
    RejectConflict,
    Replace,
}
/// How to decode a class without a registered decoder.
///
/// A custom C++ streamer can write bytes that differ from its StreamerInfo.
/// For such classes, use [`DecoderRegistry::require_registration`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetadataPolicy {
    /// Try the supported conventional layouts described by StreamerInfo.
    Automatic,
    /// Require [`DecoderRegistry::approve_conventional`] for each unfamiliar class.
    Strict,
}
/// The source of an executable decoding plan, distinct from catalog evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecoderInterpretation {
    Registered,
    Conventional,
}

/// Chooses decoders when preparing a read. Changes affect only future plans.
pub struct DecoderRegistry {
    entries: Vec<Registration>,
    memberwise: Vec<memberwise::Registration>,
    custom_only: Vec<Vec<u8>>,
    metadata_policy: MetadataPolicy,
    approved: Vec<(Vec<u8>, u16, u32)>,
}
struct Registration {
    name: Vec<u8>,
    version: u16,
    factory: Rc<dyn DecoderFactory>,
    collection_header: bool,
    explicit: bool,
}
impl DecoderRegistry {
    /// Start with no decoders and [`MetadataPolicy::Strict`].
    pub fn empty() -> Self {
        Self {
            entries: Vec::new(),
            memberwise: Vec::new(),
            custom_only: Vec::new(),
            metadata_policy: MetadataPolicy::Strict,
            approved: Vec::new(),
        }
    }
    /// Use the built-in decoders and [`MetadataPolicy::Automatic`].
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
                explicit: false,
            });
        }
        registry.entries.push(Registration {
            name: b"TClonesArray".to_vec(),
            version: 4,
            factory: Rc::new(clones::Clones),
            collection_header: true,
            explicit: false,
        });
        for profile in crate::vector::VectorProfile::ALL {
            registry.entries.push(Registration {
                name: profile.name.to_vec(),
                version: crate::vector::CLASS_VERSION,
                factory: Rc::new(vector::VectorDecoder(profile)),
                collection_header: false,
                explicit: false,
            });
        }
        registry.entries.push(Registration {
            name: crate::vector::LORENTZ_NAME.to_vec(),
            version: crate::vector::CLASS_VERSION,
            factory: Rc::new(vector::LorentzVectorDecoder),
            collection_header: false,
            explicit: false,
        });
        for kind in crate::StringEncoding::ALL {
            let evidence = kind.evidence();
            registry.entries.push(Registration {
                name: evidence.name.to_vec(),
                version: evidence.version,
                factory: Rc::new(strings::StringDecoder(kind)),
                collection_header: false,
                explicit: false,
            });
        }
        for metadata in metadata_objects::MetadataObject::ALL {
            registry.entries.push(Registration {
                name: metadata.name.to_vec(),
                version: metadata.version,
                factory: Rc::new(metadata),
                collection_header: false,
                explicit: false,
            });
        }
        registry.install_standard_memberwise();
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
            entry.explicit = true;
        } else {
            self.entries.push(Registration {
                name: name.to_vec(),
                version,
                factory,
                collection_header: false,
                explicit: true,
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
        ) || crate::vector::VectorClass::named(name).is_some()
            || crate::StringEncoding::named(name).is_some()
            || metadata_name_field(name).is_some()
            || self.custom_only.iter().any(|class| class == name)
    }
    pub fn set_metadata_policy(&mut self, policy: MetadataPolicy) {
        self.metadata_policy = policy;
    }
    /// Allow a specific class name, version and checksum in strict mode.
    /// Only approve layouts you know use conventional ROOT streaming.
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
    pub(crate) fn has_registration(
        &self,
        name: &[u8],
        version: u16,
        require_explicit: bool,
    ) -> bool {
        self.entries.iter().any(|entry| {
            entry.name == name && entry.version == version && (!require_explicit || entry.explicit)
        })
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
        element: Option<clones::ElementSource>,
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
        .map_err(|e| {
            annotate_transport(
                e,
                &request.source,
                None,
                "prepare",
                budget,
                request.transport(),
            )
        })?;
        if !std::ptr::eq(prepared.data.budget.identity(), budget.identity())
            || !prepared.source_class().same_definition(&request.source)
            || prepared.interpretation() != request.interpretation
            || prepared.transport() != request.transport()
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

/// Binds an objectwise decoder to validated source metadata before reading values.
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
/// Source evidence, child bindings and resource limits for preparing a decoder.
pub struct DecodeRequest<'a> {
    source: SourceClass,
    registry: &'a DecoderRegistry,
    budget: &'a MemoryBudget,
    depth: usize,
    element: Option<clones::ElementSource>,
    interpretation: DecoderInterpretation,
}
impl DecodeRequest<'_> {
    /// The element class from the collection header, if available. An empty
    /// dataset may have no header from which to identify the class.
    pub fn element_class(&self) -> Option<&SourceClass> {
        self.element.as_ref().map(|element| &element.source)
    }
    /// The transport selected for this representation during preparation.
    pub fn transport(&self) -> DecodeTransport {
        self.element
            .as_ref()
            .map_or(DecodeTransport::Objectwise, |element| element.transport)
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
                transport: self.transport(),
                embedded_vector: crate::vector::VectorProfile::named(self.source.name()).is_some(),
                body: Box::new(plan),
                budget: self.budget.clone(),
                _charge: charge,
            }),
        })
    }
    pub fn error(&self, kind: ErrorKind, context: &'static str) -> Error {
        annotate_transport(
            Error::codec(kind, context),
            &self.source,
            None,
            "prepare",
            self.budget,
            self.transport(),
        )
    }
}
struct PreparedData {
    source: SourceClass,
    schema: Schema,
    framing: DecoderFraming,
    interpretation: DecoderInterpretation,
    transport: DecodeTransport,
    embedded_vector: bool,
    body: Box<dyn DecoderPlan>,
    budget: MemoryBudget,
    _charge: Reservation,
}
/// A decoder bound to one source class, transport and logical schema.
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
        self.data.transport
    }
    pub(crate) fn annotate(
        &self,
        error: Error,
        key_offset: Option<u64>,
        stage: &'static str,
    ) -> Error {
        annotate_transport(
            error,
            self.source_class(),
            key_offset,
            stage,
            &self.data.budget,
            self.transport(),
        )
    }
    pub(crate) fn load_value(
        &self,
        mut input: Wire<'_>,
        key_offset: u64,
    ) -> Result<LoadedObject, Error> {
        let budget = &self.data.budget;
        let charge = budget.reserve(LoadedObject::control_bytes())?;
        let mut storage = crate::value::slots(budget, self.schema())?;
        let mut builder = RecordBuilder::new(self.schema(), &mut storage);
        self.run(&mut input, &mut builder, Some(key_offset))?;
        input.finish()?;
        crate::value::validate(&mut storage)?;
        Ok(LoadedObject::new(
            self.schema().clone(),
            self.source_class().clone(),
            storage,
            charge,
        ))
    }

    pub(crate) fn run(
        &self,
        input: &mut Wire<'_>,
        output: &mut RecordBuilder<'_>,
        key_offset: Option<u64>,
    ) -> Result<(), Error> {
        let result = (|| match self.data.framing {
            DecoderFraming::Counted => {
                let (version, mut body) = input.frame_any()?;
                if version != self.source_class().version() {
                    body.at -= size_of::<u16>();
                    let mut error = self.annotate(
                        body.unsupported("nested source version differs from prepared decoder"),
                        key_offset,
                        "decode",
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
            framing => {
                if framing == DecoderFraming::UncountedVersion {
                    let version = input.u16()?;
                    if version != self.source_class().version() {
                        let mut error = self.annotate(
                            input.unsupported(
                                "uncounted source version differs from prepared decoder",
                            ),
                            key_offset,
                            "decode",
                        );
                        error.object_context_mut().unwrap().observed_version = Some(version);
                        return Err(error);
                    }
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
        result.map_err(|e| self.annotate(e, key_offset, "decode"))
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
        self.run_child(child, &mut builder)
    }

    // Public factories supply a child and destination separately, so decode_child
    // checks both. The conventional plan builds the field from that exact child.
    fn run_child(
        &mut self,
        child: &PreparedDecoder,
        builder: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        if child.data.embedded_vector {
            let mut frame = self.wire.frame(crate::vector::STREAMER_FRAME)?;
            child.run(&mut frame, builder, self.key_offset)?;
            frame.finish()
        } else {
            child.run(&mut self.wire, builder, self.key_offset)
        }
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
/// The class, stage and storage location associated with an object decoding error.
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
    error: Error,
    source: &SourceClass,
    key_offset: Option<u64>,
    stage: &'static str,
    budget: &MemoryBudget,
) -> Error {
    annotate_transport(
        error,
        source,
        key_offset,
        stage,
        budget,
        DecodeTransport::Objectwise,
    )
}
pub(crate) fn annotate_transport(
    mut error: Error,
    source: &SourceClass,
    key_offset: Option<u64>,
    stage: &'static str,
    budget: &MemoryBudget,
    transport: DecodeTransport,
) -> Error {
    if let Some(context) = error.object_context_mut() {
        if context.key_offset.is_none() {
            context.key_offset = key_offset;
        }
    } else {
        error.set_object_context(ObjectContext {
            source: SourceIdentity::new(source),
            key_offset,
            transport,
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
    pub(crate) fn directory_offset(&self) -> u64 {
        self.keys.directory_offset()
    }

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
        self.prepare_object_in(key, registry, self.key_catalog())
    }

    pub(crate) fn prepare_object_in(
        &self,
        key: &KeyDescriptor<'_>,
        registry: &DecoderRegistry,
        keys: KeyCatalog,
    ) -> Result<ObjectPlan, Error> {
        self.check_cancelled("preparing standalone object", key.offset())?;
        let mut observed_version = None;
        let mut observed_transport = DecodeTransport::Objectwise;
        let result = (|| {
            let bytes = self.payload_in(key, key.class_name(), keys.directory_offset())?;
            let origin = key.offset() + key.key_bytes() as u64;
            let vector = crate::vector::VectorClass::named(key.class_name());
            let string = crate::StringEncoding::named(key.class_name());
            if vector.is_some() || string.is_some() {
                drop(bytes);
                let budget = self.memory_budget();
                let catalog = self.collection_catalog()?;
                let source = if let Some(profile) = vector {
                    catalog.vector_class(profile, None)?
                } else {
                    catalog.string_class(string.expect("string key"), None)?
                };
                let decoder = registry.prepare(source, &budget, 0)?;
                let charge = budget.reserve(size_of::<ObjectPlan>() as u64)?;
                return Ok(ObjectPlan {
                    decoder,
                    keys,
                    key_offset: key.offset(),
                    _charge: charge,
                });
            }
            let selector = (|| {
                let mut wire = Wire::new(bytes.as_slice(), origin);
                let (version, _) = wire.frame_any()?;
                observed_version = Some(version);
                if registry.needs_collection_header(key.class_name(), version) {
                    clones::selector(
                        key.class_name(),
                        &Wire::new(bytes.as_slice(), origin),
                        &self.memory_budget(),
                    )
                } else {
                    Ok(None)
                }
            })()
            .map_err(|error| key.attribute_payload_error(error))?;
            if let Some(selector) = &selector {
                observed_transport = selector.transport();
            }
            drop(bytes);
            let catalog = self.source_catalog()?;
            let source = catalog.resolve(key.class_name(), observed_version)?;
            let budget = self.memory_budget();
            let element = selector
                .as_ref()
                .map(|selector| selector.resolve(&catalog))
                .transpose()?;
            let decoder = registry.prepare_with_element(source, &budget, 0, element)?;
            let charge = budget.reserve(std::mem::size_of::<ObjectPlan>() as u64)?;
            Ok(ObjectPlan {
                decoder,
                keys,
                key_offset: key.offset(),
                _charge: charge,
            })
        })();
        result
            .and_then(|plan| {
                self.check_cancelled("preparing standalone object", key.offset())?;
                Ok(plan)
            })
            .map_err(|mut error: Error| {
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
                        transport: observed_transport,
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
            let bytes = self.payload_in(&key, key.class_name(), plan.directory_offset())?;
            self.check_cancelled("decoding standalone object", key.offset())?;
            plan.decoder
                .load_value(
                    Wire::new(bytes.as_slice(), key.offset() + key.key_bytes() as u64),
                    key.offset(),
                )
                .map_err(|error| key.attribute_payload_error(error))
        })();
        result
            .and_then(|mut value| {
                self.check_cancelled("publishing standalone object", plan.key_offset)?;
                value.set_standalone_key(plan.key_offset);
                Ok(value)
            })
            .map_err(|e| plan.decoder.annotate(e, Some(plan.key_offset), "load"))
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
        let physics = PhysicsRecord::validate(source)
            .map_err(|message| request.error(ErrorKind::Unsupported, message))?;
        let base = request.prepare_child(b"TObject", Some(1))?;
        let momentum = if physics == PhysicsRecord::Lorentz {
            Some(request.prepare_child(b"TVector3", None)?)
        } else {
            None
        };
        let dimensions = if momentum.is_some() { 4 } else { 3 };
        let schema = PhysicsRecord::schema(source, &budget, &base, momentum.as_ref())?;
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
#[derive(Clone, Copy, PartialEq, Eq)]
enum PhysicsRecord {
    Lorentz,
    Vector,
}
impl PhysicsRecord {
    fn scalar_names(self) -> &'static [&'static [u8]] {
        match self {
            Self::Lorentz => &[b"fE"],
            Self::Vector => &[b"fX", b"fY", b"fZ"],
        }
    }

    fn validate(source: &SourceClass) -> Result<Self, &'static str> {
        let (record, checksum) = match (source.name(), source.version()) {
            (b"TLorentzVector", 4) => (Self::Lorentz, 0xe3dec1a1),
            (b"TVector3", 3) => (Self::Vector, 0xabb6be1e),
            _ => return Err("standard physics class"),
        };
        if source.checksum() != Some(checksum) {
            return Err("physics source checksum is not qualified");
        }
        let mut members = source.members();
        if !members.next().is_some_and(|member| {
            member.name == b"TObject" && member.type_code == 66 && member.base_version == Some(1)
        }) {
            return Err("physics base declaration");
        }
        if record == Self::Lorentz
            && !members.next().is_some_and(|member| {
                member.name == b"fP" && member.type_name == b"TVector3" && member.type_code == 61
            })
        {
            return Err("physics momentum declaration");
        }
        for name in record.scalar_names() {
            if !members.next().is_some_and(|member| {
                member.name == *name
                    && member.matches_type_name(b"double")
                    && member.type_code == 8
                    && member.array_dim == 0
                    && member.array_len == 0
            }) {
                return Err("physics scalar declaration");
            }
        }
        if members.next().is_some() {
            return Err("extra physics source members");
        }
        Ok(record)
    }

    fn schema(
        source: &SourceClass,
        budget: &MemoryBudget,
        base: &PreparedDecoder,
        momentum: Option<&PreparedDecoder>,
    ) -> Result<Schema, Error> {
        let base = RecordField {
            name: b"TObject",
            value: FieldType::Record(base.schema()),
        };
        let scalar = |name| RecordField {
            name,
            value: FieldType::Primitive(PrimitiveType::F64),
        };
        if let Some(momentum) = momentum {
            Schema::record(
                budget,
                source.name(),
                &[
                    base,
                    RecordField {
                        name: b"fP",
                        value: FieldType::Record(momentum.schema()),
                    },
                    scalar(b"fE"),
                ],
            )
        } else {
            Schema::record(
                budget,
                source.name(),
                &[base, scalar(b"fX"), scalar(b"fY"), scalar(b"fZ")],
            )
        }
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
