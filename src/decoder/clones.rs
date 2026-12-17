use super::*;

pub(crate) const NAME: &[u8] = b"TClonesArray";
pub(crate) const VERSION: u16 = 4;
pub(crate) const CHECKSUM: u32 = 0xb6c0ca63;

pub(crate) fn admits(class: crate::MetadataClass<'_>) -> bool {
    class.name == NAME && class.version == VERSION && class.checksum == Some(CHECKSUM)
}

pub(crate) struct Selector {
    name: BudgetBuffer,
    version: u16,
    transport: DecodeTransport,
}
pub(crate) struct ElementSource {
    pub(crate) source: SourceClass,
    pub(super) transport: DecodeTransport,
}
impl Selector {
    pub(crate) fn transport(&self) -> DecodeTransport {
        self.transport
    }
    pub(crate) fn resolve(&self, catalog: &SourceCatalog) -> Result<ElementSource, Error> {
        let source = catalog.resolve(self.name.as_slice(), Some(self.version))?;
        Ok(ElementSource {
            source,
            transport: self.transport,
        })
    }
}
pub(crate) fn class_selector<'a>(
    wire: &Wire<'_>,
    bytes: &'a [u8],
) -> Result<(&'a [u8], u16), Error> {
    let split = bytes
        .iter()
        .rposition(|&byte| byte == b';')
        .ok_or_else(|| wire.bad("missing contained class version"))?;
    let (name, version) = bytes.split_at(split);
    if name.is_empty() || name.contains(&0) || version.len() == 1 {
        return Err(wire.bad("invalid contained class selector"));
    }
    let mut value = 0u16;
    for &digit in &version[1..] {
        if !digit.is_ascii_digit() {
            return Err(wire.bad("invalid contained class version"));
        }
        value = value
            .checked_mul(10)
            .and_then(|value| value.checked_add((digit - b'0') as u16))
            .ok_or_else(|| wire.bad("contained class version overflow"))?;
    }
    Ok((name, value))
}
pub(crate) const BYPASS_STREAMER: u32 = 1 << 12;
fn transport(wire: &mut Wire<'_>) -> Result<DecodeTransport, Error> {
    Ok(if wire.tobject_bits()? & BYPASS_STREAMER != 0 {
        DecodeTransport::Memberwise
    } else {
        DecodeTransport::Objectwise
    })
}
pub(crate) fn selector(
    class: &[u8],
    wire: &Wire<'_>,
    budget: &MemoryBudget,
) -> Result<Option<Selector>, Error> {
    if class != NAME {
        return Ok(None);
    }
    let mut wire = wire.clone();
    let mut body = wire.frame(VERSION)?;
    let transport = transport(&mut body)?;
    body.string()?;
    let bytes = body.string()?;
    let (name, version) = class_selector(&body, bytes)?;
    let mut owned = budget.allocate_buffer(name.len())?;
    owned.as_mut_slice().copy_from_slice(name);
    Ok(Some(Selector {
        name: owned,
        version,
        transport,
    }))
}
pub(super) struct Clones;
struct Plan {
    base: PreparedDecoder,
    element: ElementPlan,
}
pub(crate) enum ElementPlan {
    Objectwise(PreparedDecoder),
    Memberwise(PreparedMemberwiseDecoder),
}
impl ElementPlan {
    pub(crate) fn schema(&self) -> &Schema {
        match self {
            Self::Objectwise(plan) => plan.schema(),
            Self::Memberwise(plan) => plan.schema(),
        }
    }
    pub(crate) fn source(&self) -> &SourceClass {
        match self {
            Self::Objectwise(plan) => plan.source_class(),
            Self::Memberwise(plan) => plan.source_class(),
        }
    }
}
impl DecoderFactory for Clones {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        if request.source().checksum() != Some(CHECKSUM) {
            return Err(request.error(
                ErrorKind::Unsupported,
                "unqualified TClonesArray declaration",
            ));
        }
        let element = request.element_class().ok_or_else(|| {
            request.error(
                ErrorKind::Unsupported,
                "collection element class requires serialized header evidence",
            )
        })?;
        let element = match request.transport() {
            DecodeTransport::Objectwise => ElementPlan::Objectwise(
                request.prepare_child(element.name(), Some(element.version()))?,
            ),
            DecodeTransport::Memberwise => ElementPlan::Memberwise(
                request.prepare_memberwise_child(element.name(), element.version())?,
            ),
            DecodeTransport::Split => {
                return Err(
                    request.error(ErrorKind::Unsupported, "split collection uses a TTree plan")
                );
            }
        };
        let base = request.prepare_child(
            crate::physics::OBJECT_V1.name,
            Some(crate::physics::OBJECT_V1.version),
        )?;
        let schema = Schema::record(
            &request.memory_budget(),
            b"TClonesArray",
            &[
                RecordField {
                    name: b"TObject",
                    value: FieldType::Record(base.schema()),
                },
                RecordField {
                    name: b"name",
                    value: FieldType::Bytes,
                },
                RecordField {
                    name: b"lower_bound",
                    value: FieldType::Primitive(PrimitiveType::I32),
                },
                RecordField {
                    name: b"elements",
                    value: FieldType::SequenceOptional(element.schema()),
                },
            ],
        )?;
        request.finish(schema, DecoderFraming::Counted, Plan { base, element })
    }
}
impl DecoderPlan for Plan {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        if transport(&mut input.wire.clone())? != input.prepared.transport() {
            return Err(input.error(
                ErrorKind::Unsupported,
                "collection transport differs from prepared layout",
            ));
        }
        // prepare builds both fields from these exact child plans. As in
        // conventional records, no schema walk is needed per collection.
        let mut base = output.record_at(0)?;
        debug_assert!(base.compatible(self.base.schema()));
        input.run_child(&self.base, &mut base)?;
        let name = input.wire.string()?;
        output.set_bytes(b"name", name)?;
        let bytes = input.wire.string()?;
        let (name, version) = class_selector(&input.wire, bytes)?;
        if name != self.element.source().name() || version != self.element.source().version() {
            return Err(input.error(
                ErrorKind::Unsupported,
                "contained class differs from prepared sequence decoder",
            ));
        }
        let len = match self.element {
            ElementPlan::Objectwise(_) => input.wire.count()?,
            ElementPlan::Memberwise(_) => {
                let count = input.read_u32()? as i32;
                usize::try_from(count).map_err(|_| {
                    input.error(
                        ErrorKind::Unsupported,
                        "negative or sparse memberwise collection extent",
                    )
                })?
            }
        };
        let lower = input.wire.u32()? as i32;
        if len > input.wire.remaining() || lower as i64 + len as i64 > i32::MAX as i64 {
            return Err(input.error(ErrorKind::Malformed, "invalid collection extent"));
        }
        if let ElementPlan::Memberwise(child) = &self.element {
            let bytes = len
                .checked_mul(child.bytes_per_slot())
                .ok_or_else(|| input.wire.bad("memberwise collection extent overflow"))?;
            match bytes.cmp(&input.wire.remaining()) {
                std::cmp::Ordering::Less => {
                    return Err(input.error(
                        ErrorKind::Unsupported,
                        "memberwise collection has data outside the admitted dense action layout",
                    ));
                }
                std::cmp::Ordering::Greater => {
                    return Err(input.wire.bad("truncated dense memberwise collection"));
                }
                std::cmp::Ordering::Equal => (),
            }
        }
        output.set(b"lower_bound", ScalarValue::I32(lower))?;
        let mut sequence = output.sequence(b"elements", len)?;
        let child = match &self.element {
            ElementPlan::Objectwise(child) => child,
            ElementPlan::Memberwise(child) => return input.decode_memberwise(child, &mut sequence),
        };
        debug_assert!(sequence.compatible(child.schema()));
        let mut decoder = SequenceDecoder::bound(child, &mut sequence)?;
        for index in 0..len {
            match input.wire.u8() {
                Ok(1) => decoder.decode(input, index),
                Ok(0) => decoder.absent(index),
                Ok(_) => Err(input.error(ErrorKind::Malformed, "invalid collection presence flag")),
                Err(error) => Err(error),
            }
            .map_err(|mut error| {
                error.set_element_index(index);
                error
            })?;
        }
        Ok(())
    }
}

// For byte-counted objects the framing is a checked index: empty slots take
// one flag byte, and each present slot carries its own byte count. Keep offsets,
// never references into a basket that may be evicted.
pub(crate) enum SlotValue {
    Record(LoadedObject),
    Scalar(ScalarValue),
}
type Spans = crate::resources::BudgetArray<Option<std::ops::Range<usize>>>;

/// Index one entry and keep a single decoded slot. A row borrowing a record
/// holds its own handle, so it survives reads of other slots and entries.
#[derive(Default)]
pub(crate) struct Slots {
    spans: Option<Spans>,
    len: Option<usize>,
    position: Option<usize>,
    value: Option<LoadedObject>,
}

impl PreparedDecoder {
    pub(crate) fn clone_element(&self) -> Option<&ElementPlan> {
        Some(&self.plan::<Plan>()?.element)
    }
    pub(crate) fn indexed_element(&self) -> Option<&Self> {
        match self.clone_element()? {
            ElementPlan::Objectwise(child) if child.data.framing == DecoderFraming::Counted => {
                Some(child)
            }
            _ => None,
        }
    }
}

impl Slots {
    pub(crate) fn advance(&mut self) {
        self.len = None;
        self.position = None;
    }

    fn open(&mut self, mut wire: Wire<'_>, child: &PreparedDecoder) -> Result<(), Error> {
        let mut body = wire.frame(VERSION)?;
        wire.finish()?;
        if body.tobject_bits()? & BYPASS_STREAMER != 0 {
            return Err(body.unsupported("collection transport differs from prepared layout"));
        }
        body.string()?;
        let class = body.string()?;
        let (name, version) = class_selector(&body, class)?;
        if name != child.source_class().name() || version != child.source_class().version() {
            return Err(body.unsupported("contained class differs from prepared sequence decoder"));
        }
        let len = body.count()?;
        let lower = body.u32()? as i32;
        if len > body.remaining() || lower as i64 + len as i64 > i32::MAX as i64 {
            return Err(body.bad("invalid collection extent"));
        }
        if self
            .spans
            .as_ref()
            .is_none_or(|spans| spans.as_slice().len() < len)
        {
            self.spans = None;
            self.spans = Some(Spans::empty_slots(&child.data.budget, len)?);
        }
        let spans = self.spans.as_mut().expect("allocated slot index");
        for (index, slot) in spans.as_mut_slice()[..len].iter_mut().enumerate() {
            match body.u8()? {
                0 => *slot = None,
                1 => {
                    let start = body.at;
                    body.frame(version).map_err(|mut err| {
                        err.set_element_index(index);
                        err
                    })?;
                    *slot = Some(start..body.at);
                }
                _ => return Err(body.bad("invalid collection presence flag")),
            }
        }
        body.finish()?;
        self.len = Some(len);
        Ok(())
    }

    pub(crate) fn load(
        &mut self,
        wire: Wire<'_>,
        child: &PreparedDecoder,
        key: u64,
        index: usize,
        member: Option<&[u8]>,
    ) -> Result<SlotValue, Error> {
        if self.len.is_none() {
            self.open(wire.clone(), child)?;
        }
        let spans = self.spans.as_ref().expect("indexed entry");
        let span = spans.as_slice()[..self.len.expect("indexed entry")]
            .get(index)
            .ok_or_else(|| {
                Error::codec(ErrorKind::InvalidRequest, "collection index out of bounds")
            })?
            .as_ref()
            .ok_or_else(|| Error::codec(ErrorKind::InvalidRequest, "empty collection slot"))?;
        if self.position == Some(index)
            && let Some(object) = &self.value
        {
            return Ok(SlotValue::Record(object.clone()));
        }
        let mut wire = wire.slice(span.clone())?;
        if let Some(name) = member
            && let Some(value) = child.inline_member(wire.clone(), name)?
        {
            return Ok(SlotValue::Scalar(value));
        }
        let object = LoadedObject::decode_slot(
            self.value.take(),
            child.schema(),
            child.source_class(),
            &child.data.budget,
            |builder| {
                child.run(&mut wire, builder, Some(key))?;
                wire.finish()
            },
        )?;
        self.value = Some(object.clone());
        self.position = Some(index);
        Ok(SlotValue::Record(object))
    }
}
