use super::*;
use crate::SequenceBuilder;

/// A factory for dense memberwise actions. Objectwise registration does not
/// qualify a class for this transport.
pub trait MemberwiseDecoderFactory {
    fn prepare(
        &self,
        request: &MemberwiseDecodeRequest<'_>,
    ) -> Result<PreparedMemberwiseDecoder, Error>;
}

/// Execute the declared dense layout across all slots of one collection.
pub trait MemberwiseDecoderPlan {
    fn decode(
        &self,
        input: &mut MemberwiseDecodeContext<'_>,
        output: &mut DenseSequenceBuilder<'_, '_>,
    ) -> Result<(), Error>;
}

pub(super) struct Registration {
    name: Vec<u8>,
    version: u16,
    factory: Rc<dyn MemberwiseDecoderFactory>,
}

impl DecoderRegistry {
    pub(super) fn install_standard_memberwise(&mut self) {
        for &class in crate::physics::MEMBERWISE {
            self.memberwise.push(Registration {
                name: class.name.to_vec(),
                version: class.version,
                factory: Rc::new(class),
            });
        }
    }

    /// Register an exact memberwise class/version independently of the
    /// ordinary objectwise decoder. A replacement affects future plans.
    pub fn register_memberwise(
        &mut self,
        name: &[u8],
        version: u16,
        factory: Rc<dyn MemberwiseDecoderFactory>,
        policy: RegistrationPolicy,
    ) -> Result<(), Error> {
        if name.is_empty() || name.contains(&0) || !(1..0x4000).contains(&version) {
            return Err(Error::codec(
                ErrorKind::Configuration,
                "invalid memberwise decoder target",
            ));
        }
        if let Some(entry) = self
            .memberwise
            .iter_mut()
            .find(|e| e.name == name && e.version == version)
        {
            if policy == RegistrationPolicy::RejectConflict {
                return Err(Error::codec(
                    ErrorKind::Configuration,
                    "conflicting memberwise decoder registration",
                ));
            }
            entry.factory = factory;
        } else {
            self.memberwise.push(Registration {
                name: name.to_vec(),
                version,
                factory,
            });
        }
        Ok(())
    }
}

impl DecodeRequest<'_> {
    pub fn prepare_memberwise_child(
        &self,
        name: &[u8],
        version: u16,
    ) -> Result<PreparedMemberwiseDecoder, Error> {
        let source = self.source.catalog().resolve(name, Some(version))?;
        let request = MemberwiseDecodeRequest {
            source,
            registry: self.registry,
            budget: self.budget,
            depth: self.depth + 1,
        };
        if request.depth > 64 {
            return Err(request.error(
                ErrorKind::Unsupported,
                "memberwise decoder dependency too deep",
            ));
        }
        let registration = self
            .registry
            .memberwise
            .iter()
            .find(|entry| entry.name == name && entry.version == version)
            .ok_or_else(|| {
                request.error(
                    ErrorKind::Unsupported,
                    "no exact memberwise decoder registration",
                )
            })?;
        let plan = registration
            .factory
            .prepare(&request)
            .map_err(|error| request.annotate(error))?;
        if !std::ptr::eq(plan.data.budget.identity(), request.budget.identity())
            || !plan.source_class().same_definition(request.source())
        {
            return Err(request.error(
                ErrorKind::InvalidHandle,
                "memberwise decoder returned a foreign source or owner",
            ));
        }
        Ok(plan)
    }
}

/// Source layout and resources for preparing a memberwise collection decoder.
pub struct MemberwiseDecodeRequest<'a> {
    source: SourceClass,
    registry: &'a DecoderRegistry,
    budget: &'a MemoryBudget,
    depth: usize,
}
impl MemberwiseDecodeRequest<'_> {
    pub fn source(&self) -> &SourceClass {
        &self.source
    }
    pub fn memory_budget(&self) -> MemoryBudget {
        self.budget.clone()
    }

    /// Some memberwise actions physically serialize a group of independently
    /// framed child objects. Prepare that exact objectwise child here.
    pub fn prepare_object_child(
        &self,
        name: &[u8],
        version: u16,
    ) -> Result<PreparedDecoder, Error> {
        let source = self.source.catalog().resolve(name, Some(version))?;
        self.registry.prepare(source, self.budget, self.depth + 1)
    }

    /// Finish a fixed-width dense action layout. All actions together must
    /// consume exactly `bytes_per_slot * slots` bytes.
    pub fn finish<P: MemberwiseDecoderPlan + 'static>(
        &self,
        schema: Schema,
        bytes_per_slot: usize,
        plan: P,
    ) -> Result<PreparedMemberwiseDecoder, Error> {
        if !schema.has_budget(self.budget) {
            return Err(self.error(
                ErrorKind::InvalidHandle,
                "memberwise schema belongs to another owner",
            ));
        }
        if bytes_per_slot == 0 || bytes_per_slot >= 0x4000_0000 {
            return Err(self.error(
                ErrorKind::InvalidRequest,
                "invalid dense memberwise action width",
            ));
        }
        let charge = self.budget.reserve(
            (std::mem::size_of::<MemberwiseData>()
                + std::mem::size_of::<P>()
                + 2 * std::mem::size_of::<usize>()) as u64,
        )?;
        Ok(PreparedMemberwiseDecoder {
            data: Rc::new(MemberwiseData {
                source: self.source.clone(),
                schema,
                bytes_per_slot,
                body: Box::new(plan),
                budget: self.budget.clone(),
                _charge: charge,
            }),
        })
    }
    fn annotate(&self, error: Error) -> Error {
        annotate_transport(
            error,
            &self.source,
            None,
            "prepare",
            self.budget,
            DecodeTransport::Memberwise,
        )
    }
    pub fn error(&self, kind: ErrorKind, context: &'static str) -> Error {
        self.annotate(Error::codec(kind, context))
    }
}

struct MemberwiseData {
    source: SourceClass,
    schema: Schema,
    bytes_per_slot: usize,
    body: Box<dyn MemberwiseDecoderPlan>,
    budget: MemoryBudget,
    _charge: Reservation,
}

/// A bound decoder for collection members stored in separate blocks.
#[derive(Clone)]
pub struct PreparedMemberwiseDecoder {
    data: Rc<MemberwiseData>,
}
impl PreparedMemberwiseDecoder {
    pub fn source_class(&self) -> &SourceClass {
        &self.data.source
    }
    pub fn schema(&self) -> &Schema {
        &self.data.schema
    }
    pub fn bytes_per_slot(&self) -> usize {
        self.data.bytes_per_slot
    }
    pub fn transport(&self) -> DecodeTransport {
        DecodeTransport::Memberwise
    }
}

impl DecodeContext<'_> {
    /// Run an exact memberwise element plan in a bounded block. Each output
    /// slot must contain a complete record before the block is accepted.
    pub fn decode_memberwise(
        &mut self,
        child: &PreparedMemberwiseDecoder,
        output: &mut SequenceBuilder<'_>,
    ) -> Result<(), Error> {
        let result = (|| {
            if !std::ptr::eq(
                self.prepared.data.budget.identity(),
                child.data.budget.identity(),
            ) {
                return Err(self.error(
                    ErrorKind::InvalidHandle,
                    "memberwise child belongs to another owner",
                ));
            }
            if !output.compatible(child.schema()) {
                return Err(self.error(
                    ErrorKind::InvalidRequest,
                    "memberwise element schema mismatch",
                ));
            }
            let size = output
                .len()
                .checked_mul(child.bytes_per_slot())
                .ok_or_else(|| self.wire.bad("memberwise block size overflow"))?;
            let origin = self.wire.origin() + self.wire.at as u64;
            let mut context = MemberwiseDecodeContext {
                wire: Wire::new(self.wire.take(size)?, origin),
                budget: &child.data.budget,
                key_offset: self.key_offset,
            };
            output.source(child.source_class())?;
            child
                .data
                .body
                .decode(&mut context, &mut DenseSequenceBuilder { output })?;
            context.wire.finish()?;
            for index in 0..output.len() {
                output
                    .validate_present_element(index)
                    .map_err(|mut error| {
                        error.set_element_index(index);
                        error
                    })?;
            }
            Ok(())
        })();
        result.map_err(|error| {
            annotate_transport(
                error,
                child.source_class(),
                self.key_offset,
                "memberwise elements",
                &child.data.budget,
                DecodeTransport::Memberwise,
            )
        })
    }
}

/// Checked construction for present records. The dense wire profile has no
/// representation for absent slots.
pub struct DenseSequenceBuilder<'a, 'storage> {
    output: &'a mut SequenceBuilder<'storage>,
}
impl DenseSequenceBuilder<'_, '_> {
    pub fn len(&self) -> usize {
        self.output.len()
    }
    pub fn is_empty(&self) -> bool {
        self.output.is_empty()
    }
    pub fn element(&mut self, index: usize) -> Result<RecordBuilder<'_>, Error> {
        self.output.element(index)
    }
}

/// The bounded input for one dense collection's memberwise actions.
pub struct MemberwiseDecodeContext<'a> {
    wire: Wire<'a>,
    budget: &'a MemoryBudget,
    key_offset: Option<u64>,
}
/// One fixed-width action group. A slot range is checked before access.
pub struct MemberwiseBlock<'a> {
    bytes: &'a [u8],
    origin: u64,
    width: usize,
}
impl<'a> MemberwiseBlock<'a> {
    pub fn slot(&self, index: usize) -> Result<&'a [u8], Error> {
        if index >= self.bytes.len() / self.width {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "memberwise slot out of bounds",
                self.origin,
                0,
            ));
        }
        let start = index * self.width;
        Ok(&self.bytes[start..start + self.width])
    }
}
impl<'a> MemberwiseDecodeContext<'a> {
    pub fn take_block(&mut self, slots: usize, width: usize) -> Result<MemberwiseBlock<'a>, Error> {
        let size = slots
            .checked_mul(width)
            .filter(|_| width != 0)
            .ok_or_else(|| self.wire.bad("invalid memberwise action block extent"))?;
        let origin = self.wire.origin() + self.wire.at as u64;
        Ok(MemberwiseBlock {
            bytes: self.wire.take(size)?,
            origin,
            width,
        })
    }
    pub fn workspace(&self, bytes: usize) -> Result<BudgetBuffer, Error> {
        self.budget.allocate_at(
            bytes,
            "memberwise workspace",
            self.wire.origin() + self.wire.at as u64,
        )
    }
    pub fn decode_object_child(
        &self,
        child: &PreparedDecoder,
        block: &MemberwiseBlock<'_>,
        index: usize,
        field: &[u8],
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        if !std::ptr::eq(self.budget.identity(), child.data.budget.identity()) {
            return Err(self.wire.error(
                ErrorKind::InvalidHandle,
                "memberwise action child belongs to another owner",
            ));
        }
        if child.transport() != DecodeTransport::Objectwise {
            return Err(self.wire.error(
                ErrorKind::InvalidRequest,
                "memberwise action requires an objectwise child",
            ));
        }
        let bytes = block.slot(index)?;
        let origin = block.origin + (index * block.width) as u64;
        let mut input = Wire::new(bytes, origin);
        let mut record = output.record(field)?;
        if !record.compatible(child.schema()) {
            return Err(input.error(
                ErrorKind::InvalidRequest,
                "memberwise action child schema mismatch",
            ));
        }
        child.run(&mut input, &mut record, self.key_offset)?;
        input
            .finish()
            .map_err(|error| child.annotate(error, self.key_offset, "memberwise action"))
    }
}

struct Physics {
    base: PreparedDecoder,
    momentum: Option<PreparedDecoder>,
}
impl MemberwiseDecoderFactory for crate::physics::ClassVersion {
    fn prepare(
        &self,
        request: &MemberwiseDecodeRequest<'_>,
    ) -> Result<PreparedMemberwiseDecoder, Error> {
        let source = request.source();
        self.validate(source)
            .map_err(|message| request.error(ErrorKind::Unsupported, message))?;
        let base = request.prepare_object_child(
            crate::physics::OBJECT_V1.name,
            crate::physics::OBJECT_V1.version,
        )?;
        let momentum = if self.layout == crate::physics::Layout::Lorentz {
            Some(request.prepare_object_child(
                crate::physics::VECTOR3_V3.name,
                crate::physics::VECTOR3_V3.version,
            )?)
        } else {
            None
        };
        let schema = Physics::schema(source, &request.memory_budget(), &base, momentum.as_ref())?;
        let width = 10 + if momentum.is_some() { 40 + 8 } else { 3 * 8 };
        request.finish(schema, width, Physics { base, momentum })
    }
}
impl Physics {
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
impl MemberwiseDecoderPlan for Physics {
    fn decode(
        &self,
        input: &mut MemberwiseDecodeContext<'_>,
        output: &mut DenseSequenceBuilder<'_, '_>,
    ) -> Result<(), Error> {
        let count = output.len();
        let base = input.take_block(count, 10)?;
        if let Some(momentum) = &self.momentum {
            let vectors = input.take_block(count, 40)?;
            let energy = input.take_block(count, 8)?;
            for index in 0..count {
                at_slot(index, || {
                    let mut row = output.element(index)?;
                    input.decode_object_child(&self.base, &base, index, b"TObject", &mut row)?;
                    input.decode_object_child(momentum, &vectors, index, b"fP", &mut row)?;
                    scalar(&mut row, b"fE", &energy, index)
                })?;
            }
        } else {
            let x = input.take_block(count, 8)?;
            let y = input.take_block(count, 8)?;
            let z = input.take_block(count, 8)?;
            for index in 0..count {
                at_slot(index, || {
                    let mut row = output.element(index)?;
                    input.decode_object_child(&self.base, &base, index, b"TObject", &mut row)?;
                    scalar(&mut row, b"fX", &x, index)?;
                    scalar(&mut row, b"fY", &y, index)?;
                    scalar(&mut row, b"fZ", &z, index)
                })?;
            }
        }
        Ok(())
    }
}

fn scalar(
    output: &mut RecordBuilder<'_>,
    name: &[u8],
    block: &MemberwiseBlock<'_>,
    index: usize,
) -> Result<(), Error> {
    let bytes = block
        .slot(index)?
        .try_into()
        .expect("eight-byte memberwise scalar");
    output.set(name, ScalarValue::F64(f64::from_be_bytes(bytes)))
}

fn at_slot(index: usize, decode: impl FnOnce() -> Result<(), Error>) -> Result<(), Error> {
    decode().map_err(|mut error| {
        error.set_element_index(index);
        error
    })
}
