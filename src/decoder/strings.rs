use super::*;
use crate::strings::{self, StringEncoding};

pub(super) struct StringDecoder(pub StringEncoding);

impl DecoderFactory for StringDecoder {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        let expected = self.0.evidence();
        let source = request.source();
        if source.name() != expected.name
            || source.version() != expected.version
            || source
                .checksum()
                .is_some_and(|_| source.checksum() != expected.checksum)
        {
            return Err(request.error(
                ErrorKind::Unsupported,
                "unqualified string class dictionary",
            ));
        }
        let schema = Schema::record(
            &request.memory_budget(),
            expected.name,
            &[RecordField {
                name: strings::VALUE,
                value: FieldType::Bytes,
            }],
        )?;
        request.finish(schema, DecoderFraming::Unframed, StringDecoder(self.0))
    }
}

impl DecoderPlan for StringDecoder {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        output.set_bytes(strings::VALUE, strings::read_value(&mut input.wire)?)
    }
}
