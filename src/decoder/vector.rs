use super::*;
use crate::vector::{CLASS_VERSION, VALUES, VectorProfile};

pub(super) struct VectorDecoder(pub VectorProfile);

impl DecoderFactory for VectorDecoder {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        let source = request.source();
        if source.name() != self.0.name
            || source.version() != CLASS_VERSION
            || source
                .checksum()
                .is_some_and(|checksum| checksum != self.0.checksum)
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
