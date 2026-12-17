use super::*;
use crate::vector::{CLASS_VERSION, VALUES, VectorProfile};

pub(super) struct VectorDecoder(pub VectorProfile);
pub(super) struct LorentzVectorDecoder;

impl DecoderFactory for LorentzVectorDecoder {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        let source = request.source();
        if source.name() != crate::vector::LORENTZ_NAME
            || source.version() != CLASS_VERSION
            || source
                .checksum()
                .is_some_and(|checksum| checksum != crate::vector::LORENTZ_CHECKSUM)
        {
            return Err(request.error(
                ErrorKind::Unsupported,
                "unqualified Lorentz vector dictionary",
            ));
        }
        let element = request.prepare_child(
            crate::physics::LORENTZ_V4.name,
            Some(crate::physics::LORENTZ_V4.version),
        )?;
        let schema = Schema::record(
            &request.memory_budget(),
            crate::vector::LORENTZ_NAME,
            &[RecordField {
                name: VALUES,
                value: FieldType::Sequence(element.schema()),
            }],
        )?;
        request.finish(schema, DecoderFraming::Unframed, LorentzVectorPlan(element))
    }
}

struct LorentzVectorPlan(PreparedDecoder);

impl PreparedDecoder {
    pub(crate) fn vector_element(&self) -> Option<&Self> {
        Some(&self.plan::<LorentzVectorPlan>()?.0)
    }
}

impl DecoderPlan for LorentzVectorPlan {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        let count = input.wire.count()?;
        // Each element requires at least a byte count and its class version.
        if count > input.wire.remaining() / 6 {
            return Err(input.wire.bad("vector element count exceeds entry extent"));
        }
        let mut sequence = output.sequence(VALUES, count)?;
        let mut elements = input.bind_sequence(&self.0, &mut sequence)?;
        for index in 0..count {
            elements.decode(input, index)?;
        }
        Ok(())
    }
}

impl DecoderFactory for VectorDecoder {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        let source = request.source();
        let modern = source.name() == self.0.name
            && source.version() == CLASS_VERSION
            && source
                .checksum()
                .is_none_or(|checksum| checksum == self.0.checksum);
        if !modern
            && !self
                .0
                .geant4()
                .is_some_and(|profile| source.matches_vector(profile))
        {
            return Err(request.error(
                ErrorKind::Unsupported,
                "unqualified primitive vector dictionary",
            ));
        }
        let schema = Schema::record(
            &request.memory_budget(),
            self.0.name,
            &[RecordField {
                name: VALUES,
                value: FieldType::PrimitiveSequence(self.0.kind, &[]),
            }],
        )?;
        request.finish(schema, DecoderFraming::Unframed, VectorDecoder(self.0))
    }
}

impl DecoderPlan for VectorDecoder {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        let count = input.wire.count()?;
        let bytes = count
            .checked_mul(self.0.kind.width())
            .ok_or_else(|| input.wire.bad("primitive vector length overflow"))?;
        let at = input.wire.origin() + input.wire.at as u64;
        let bytes = input.read_bytes(bytes)?;
        output
            .set_primitive_sequence_wire(VALUES, bytes)
            .map_err(|mut error| {
                if let Some(element) = error.element_index() {
                    let width = self.0.kind.width() as u64;
                    error.offset = at + element as u64 * width;
                    error.requested_bytes = width;
                }
                error
            })
    }
}
