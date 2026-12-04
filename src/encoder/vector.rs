use super::*;
use crate::vector::{VALUES, VectorProfile};

struct VectorEncoder {
    profile: VectorProfile,
    maximum: usize,
}

impl EncoderRegistry {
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
