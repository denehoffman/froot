use super::*;
use crate::SequenceView;

struct Clones {
    element: TargetClass,
    max_slots: usize,
    max_name_bytes: usize,
    skim: bool,
}

impl EncoderRegistry {
    /// Register the objectwise version-4 TClonesArray encoder for one exact
    /// element class. The supplied bounds cover serialized slots (including
    /// holes) and the byte length of the per-instance name.
    pub fn register_clones(
        &mut self,
        element: EncodeTarget<'_>,
        max_slots: usize,
        max_name_bytes: usize,
    ) -> Result<(), Error> {
        self.register_clones_plan(element, max_slots, max_name_bytes, false)
    }

    pub(crate) fn register_skim_clones(&mut self, element: EncodeTarget<'_>) -> Result<(), Error> {
        self.register_clones_plan(element, i32::MAX as usize, i32::MAX as usize, true)
    }

    fn register_clones_plan(
        &mut self,
        element: EncodeTarget<'_>,
        max_slots: usize,
        max_name_bytes: usize,
        skim: bool,
    ) -> Result<(), Error> {
        let declaration = metadata::declaration(element.name, element.version)
            .filter(|class| {
                element.transport == EncodeTransport::Objectwise
                    && [crate::physics::LORENTZ_V4, crate::physics::VECTOR3_V3]
                        .iter()
                        .any(|c| c.name == class.name && c.version == element.version)
            })
            .ok_or_else(|| {
                Error::codec(
                    ErrorKind::Unsupported,
                    "unqualified collection element target",
                )
            })?;
        self.register(
            b"TClonesArray",
            4,
            Rc::new(Clones {
                element: TargetClass {
                    declaration,
                    external_objects: None,
                },
                max_slots,
                max_name_bytes,
                skim,
            }),
            RegistrationPolicy::RejectConflict,
        )
    }
}

struct Plan {
    base: PreparedChild,
    bits: FieldHandle,
    element: PreparedChild,
    name: FieldHandle,
    lower_bound: FieldHandle,
    max_slots: usize,
    max_name_bytes: usize,
    skim: bool,
}

impl EncoderFactory for Clones {
    fn prepare(&self, request: &EncodeRequest<'_>) -> Result<PreparedEncoder, Error> {
        let budget = request.memory_budget();
        // The custom streamer writes TObject and individual element bodies.
        // The declared TObjArray base describes the C++ class hierarchy.
        let base = request.prepare_target(crate::physics::OBJECT_V1.target())?;
        let element = request.prepare_target(EncodeTarget::objectwise(
            self.element.name(),
            self.element.version(),
        ))?;
        let schema = Schema::record(
            &budget,
            request.target().name(),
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
        let field = |name: &[u8]| {
            schema
                .field_named(name)
                .map(|field| field.expect("declared collection field"))
        };
        let base_field = field(b"TObject")?;
        let bits = base_field
            .children()
            .into_iter()
            .flatten()
            .find(|field| {
                field.name() == b"fBits"
                    && field.shape() == Some(crate::Shape::Primitive(PrimitiveType::U32))
            })
            .ok_or_else(|| {
                request.error(ErrorKind::InvalidRequest, "collection base requires fBits")
            })?;
        // Mixed trees admit individual encoded rows against the writer budget.
        // The prepared plan itself is limited by ROOT's counted frame width.
        let capacity = if self.skim {
            0x3fff_ffff - 6
        } else {
            element
                .encoded_capacity()
                .checked_add(1)
                .and_then(|slot| slot.checked_mul(self.max_slots))
                .and_then(|bytes| bytes.checked_add(self.max_name_bytes))
                .and_then(|bytes| bytes.checked_add(base.encoded_capacity()))
                .and_then(|bytes| bytes.checked_add(5 + 1 + self.element.name().len() + 1 + 5 + 8))
                .filter(|_| {
                    self.max_slots <= i32::MAX as usize && self.max_name_bytes <= i32::MAX as usize
                })
                .ok_or_else(|| {
                    request.error(
                        ErrorKind::InvalidRequest,
                        "collection capacity exceeds ROOT framing",
                    )
                })?
        };
        let base = PreparedChild {
            encoder: base,
            field: base_field,
        };
        let element = PreparedChild {
            encoder: element,
            field: field(b"elements")?,
        };
        let plan = Plan {
            base: base.clone(),
            element: element.clone(),
            bits,
            name: field(b"name")?,
            lower_bound: field(b"lower_bound")?,
            max_slots: self.max_slots,
            max_name_bytes: self.max_name_bytes,
            skim: self.skim,
        };
        let mut encoder = request.finish_bound(
            schema,
            EncoderFraming::Counted,
            EncoderCapabilities::OBJECTWISE,
            capacity,
            request.collection_children([base, element])?,
            plan,
        )?;
        if self.skim {
            Rc::get_mut(&mut encoder.data)
                .expect("fresh encoder")
                .entry_capacity = Some(PreparedEncoder::clone_entry_capacity);
        }
        Ok(encoder)
    }
}

impl Plan {
    fn check_extent(&self, slots: &SequenceView<'_>, lower_bound: i32) -> Result<(), Error> {
        if slots.len() > self.max_slots
            || i64::from(lower_bound) + slots.len() as i64 > i64::from(i32::MAX)
        {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "collection extent exceeds admitted bounds",
            ));
        }
        let target = self.element.encoder.target();
        if slots.source_class().is_some_and(|source| {
            source.name() != target.name()
                || source.version() != target.version()
                || source
                    .checksum()
                    .is_some_and(|sum| sum != target.checksum())
        }) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "collection source class differs from the bound element target",
            ));
        }
        Ok(())
    }
}

impl EncoderPlan for Plan {
    fn preflight(&self, input: RecordView<'_>) -> Result<(), Error> {
        let name = input.bytes(&self.name)?;
        if name.len() > self.max_name_bytes {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "collection name exceeds admitted length",
            ));
        }
        let base = input.record(&self.base.field)?;
        if !self.skim && base.u32(&self.bits)? & ((1 << 4) | (1 << 12)) != 0 {
            return Err(Error::codec(
                ErrorKind::Unsupported,
                "persistent reference or bypass collection status",
            ));
        }
        self.base.encoder.preflight(base)?;
        let slots = input.sequence(&self.element.field)?;
        self.check_extent(&slots, input.i32(&self.lower_bound)?)?;
        for index in 0..slots.len() {
            if let Some(item) = slots.optional_row(index)? {
                self.element.encoder.preflight(item).map_err(|mut error| {
                    error.set_element_index(index);
                    error
                })?;
            }
        }
        Ok(())
    }

    fn encode(&self, input: RecordView<'_>, output: &mut EncodeContext<'_>) -> Result<(), Error> {
        output.encode_child(&self.base.encoder, &self.base.field, input)?;
        if self.skim {
            // A memberwise source becomes an objectwise stream. kBypassStreamer
            // lives in the final word of the serialized TObject base.
            let bits = input.record(&self.base.field)?.u32(&self.bits)? & !(1 << 12);
            output.bytes[output.at - 4..output.at].copy_from_slice(&bits.to_be_bytes());
        }
        let name = input.bytes(&self.name)?;
        if name.len() < 255 {
            output.write_bytes(&[name.len() as u8])?;
        } else {
            output.write_bytes(&[255])?;
            output.write_u32(name.len() as u32)?;
        }
        output.write_bytes(name)?;
        let target = self.element.encoder.target();
        let version = match target.version() {
            3 => b"3",
            4 => b"4",
            _ => unreachable!("qualified collection target"),
        };
        output.write_bytes(&[(target.name().len() + 2) as u8])?;
        output.write_bytes(target.name())?;
        output.write_bytes(b";")?;
        output.write_bytes(version)?;
        let slots = input.sequence(&self.element.field)?;
        output.write_u32(slots.len() as u32)?;
        output.write_u32(input.i32(&self.lower_bound)? as u32)?;

        // Each occupied slot is an independent object body. A hole writes
        // only its presence byte; neither form introduces a reference tag.
        output.check_child(&self.element.encoder, &self.element.field)?;
        for index in 0..slots.len() {
            let item = slots.optional_row(index)?;
            output.write_bytes(&[u8::from(item.is_some())])?;
            if let Some(item) = item {
                output.at += self
                    .element
                    .encoder
                    .run(item, &mut output.bytes[output.at..])
                    .map_err(|mut error| {
                        error.set_element_index(index);
                        error
                    })?;
            }
        }
        Ok(())
    }
}

impl PreparedEncoder {
    /// Upper bound for one preflighted object, including the counted frame.
    fn clone_entry_capacity(&self, input: RecordView<'_>) -> Result<usize, Error> {
        let input = input.rebind(self.schema());
        let base = self.data.children.as_slice()[0]
            .as_ref()
            .expect("collection base");
        let element = self.data.children.as_slice()[1]
            .as_ref()
            .expect("collection element");
        let slots = input.sequence(&element.field)?;
        let name = input.bytes(
            &self
                .schema()
                .field_named(b"name")?
                .expect("collection name"),
        )?;
        // Frame, base, TString name, "class;version", extent, presence and slot bodies.
        let overhead = 6
            + base.encoder.encoded_capacity()
            + 5
            + name.len()
            + 1
            + element.encoder.target().name().len()
            + 2
            + 8;
        slots
            .len()
            .checked_mul(1 + element.encoder.encoded_capacity())
            .and_then(|size| size.checked_add(overhead))
            .filter(|&size| size <= self.encoded_capacity())
            .ok_or_else(|| {
                Error::codec(ErrorKind::InvalidRequest, "collection exceeds ROOT framing")
            })
    }
}
