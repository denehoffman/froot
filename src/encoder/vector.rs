use super::*;
use crate::vector::{CLASS_VERSION, LORENTZ_NAME, VALUES, VectorProfile};

struct VectorEncoder {
    profile: VectorProfile,
    maximum: usize,
}

impl EncoderRegistry {
    /// Register an objectwise `std::vector<TLorentzVector>` with an explicit
    /// bound on the number of version-4 elements in each row.
    pub fn register_lorentz_vector(&mut self, max_elements: usize) -> Result<(), Error> {
        // Includes the TLorentzVector, TVector3, and their two TObject frames.
        lorentz_capacity(max_elements, 64)?;
        self.register(
            LORENTZ_NAME,
            CLASS_VERSION,
            Rc::new(LorentzVectorEncoder {
                maximum: max_elements,
            }),
            RegistrationPolicy::RejectConflict,
        )
    }
    /// Install an objectwise primitive vector target with an explicit maximum
    /// number of elements per row, including empty rows.
    pub fn register_primitive_vector(
        &mut self,
        kind: PrimitiveType,
        max_elements: usize,
    ) -> Result<(), Error> {
        let profile = VectorProfile::for_kind(kind);
        capacity(profile, max_elements)?;
        self.register(
            profile.name,
            crate::vector::CLASS_VERSION,
            Rc::new(VectorEncoder {
                profile,
                maximum: max_elements,
            }),
            RegistrationPolicy::RejectConflict,
        )
    }
}

fn lorentz_capacity(maximum: usize, element_bytes: usize) -> Result<usize, Error> {
    maximum
        .checked_mul(element_bytes)
        .and_then(|bytes| bytes.checked_add(4))
        .filter(|&bytes| maximum <= i32::MAX as usize && bytes < 0x4000_0000 - 6)
        .ok_or_else(|| {
            Error::codec(
                ErrorKind::InvalidRequest,
                "Lorentz vector collection exceeds ROOT framing",
            )
        })
}

struct LorentzVectorEncoder {
    maximum: usize,
}

impl EncoderFactory for LorentzVectorEncoder {
    fn prepare(&self, request: &EncodeRequest<'_>) -> Result<PreparedEncoder, Error> {
        let encoder = request.prepare_target(EncodeTarget::objectwise(b"TLorentzVector", 4))?;
        let schema = Schema::record(
            &request.memory_budget(),
            LORENTZ_NAME,
            &[RecordField {
                name: VALUES,
                value: FieldType::Sequence(encoder.schema()),
            }],
        )?;
        let capacity = lorentz_capacity(self.maximum, encoder.encoded_capacity())?;
        let element = PreparedChild {
            encoder,
            field: schema.field_at(0).expect("declared vector field"),
        };
        request.finish_bound(
            schema,
            EncoderFraming::Unframed,
            EncoderCapabilities::OBJECTWISE,
            capacity,
            request.collection_children([element.clone()])?,
            LorentzVectorPlan {
                element,
                maximum: self.maximum,
            },
        )
    }
}

struct LorentzVectorPlan {
    element: PreparedChild,
    maximum: usize,
}

impl EncoderPlan for LorentzVectorPlan {
    fn preflight(&self, input: RecordView<'_>) -> Result<(), Error> {
        let values = input.sequence(&self.element.field)?;
        if values.len() > self.maximum {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "Lorentz vector collection exceeds declared element count",
            ));
        }
        let target = self.element.encoder.target();
        if values.source_class().is_some_and(|source| {
            source.name() != target.name()
                || source.version() != target.version()
                || source
                    .checksum()
                    .is_some_and(|checksum| checksum != target.checksum())
        }) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "Lorentz vector source differs from the declared element target",
            ));
        }
        for index in 0..values.len() {
            self.element
                .encoder
                .preflight(values.row(index)?)
                .map_err(|mut error| {
                    error.set_element_index(index);
                    error
                })?;
        }
        Ok(())
    }

    fn encode(&self, input: RecordView<'_>, output: &mut EncodeContext<'_>) -> Result<(), Error> {
        let values = input.sequence(&self.element.field)?;
        output.check_child(&self.element.encoder, &self.element.field)?;
        output.write_u32(values.len() as u32)?;
        for index in 0..values.len() {
            output.at += self
                .element
                .encoder
                .run(values.row(index)?, &mut output.bytes[output.at..])
                .map_err(|mut error| {
                    error.set_element_index(index);
                    error
                })?;
        }
        Ok(())
    }
}

fn capacity(profile: VectorProfile, maximum: usize) -> Result<usize, Error> {
    maximum
        .checked_mul(profile.kind.width())
        .and_then(|bytes| bytes.checked_add(4))
        .filter(|&bytes| bytes < 0x4000_0000 - 6)
        .ok_or_else(|| {
            Error::codec(
                ErrorKind::InvalidRequest,
                "primitive vector capacity exceeds ROOT framing",
            )
        })
}

impl EncoderFactory for VectorEncoder {
    fn prepare(&self, request: &EncodeRequest<'_>) -> Result<PreparedEncoder, Error> {
        let schema = Schema::record(
            &request.memory_budget(),
            self.profile.name,
            &[RecordField {
                name: VALUES,
                value: FieldType::PrimitiveSequence(self.profile.kind, &[]),
            }],
        )?;
        let field = schema.field_at(0).expect("declared vector field");
        request.finish(
            schema,
            EncoderFraming::Unframed,
            EncoderCapabilities::OBJECTWISE,
            capacity(self.profile, self.maximum)?,
            &[],
            Plan {
                field,
                maximum: self.maximum,
            },
        )
    }
}

struct Plan {
    field: FieldHandle,
    maximum: usize,
}

impl EncoderPlan for Plan {
    fn preflight(&self, input: RecordView<'_>) -> Result<(), Error> {
        if input.primitive_sequence(&self.field)?.len() > self.maximum {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "primitive vector exceeds declared maximum count",
            ));
        }
        Ok(())
    }

    fn encode(&self, input: RecordView<'_>, output: &mut EncodeContext<'_>) -> Result<(), Error> {
        let values = input.primitive_sequence(&self.field)?;
        output.write_u32(values.len() as u32)?;
        let values = values.values();
        let mut bytes = [0; 8];
        let width = values.kind().width();
        for index in 0..values.len() {
            let output_bytes = &mut bytes[..width];
            values
                .get(index)
                .expect("validated primitive vector index")
                .write_wire(output_bytes);
            output.write_bytes(output_bytes)?;
        }
        Ok(())
    }
}
