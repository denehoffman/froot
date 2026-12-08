use super::*;
use crate::{StringEncoding, strings as wire_string};

struct StringCodec {
    max_bytes: usize,
}

impl EncoderRegistry {
    /// Register the exact string class with an explicit maximum value length.
    pub fn register_string(
        &mut self,
        encoding: StringEncoding,
        max_bytes: usize,
    ) -> Result<(), Error> {
        capacity(max_bytes)?;
        let target = EncodeTarget::string(encoding);
        self.register(
            target.name,
            target.version,
            Rc::new(StringCodec { max_bytes }),
            RegistrationPolicy::RejectConflict,
        )
    }
}

fn capacity(max_bytes: usize) -> Result<usize, Error> {
    max_bytes
        .checked_add(5)
        .filter(|&bytes| bytes < 0x4000_0000)
        .ok_or_else(|| {
            Error::codec(
                ErrorKind::InvalidRequest,
                "string exceeds ROOT output limits",
            )
        })
}

impl EncoderFactory for StringCodec {
    fn prepare(&self, request: &EncodeRequest<'_>) -> Result<PreparedEncoder, Error> {
        let schema = Schema::record(
            &request.memory_budget(),
            request.target().name(),
            &[RecordField {
                name: wire_string::VALUE,
                value: FieldType::Bytes,
            }],
        )?;
        let field = schema.field_at(0).expect("declared string bytes");
        let mut encoder = request.finish(
            schema,
            EncoderFraming::Unframed,
            EncoderCapabilities::OBJECTWISE,
            capacity(self.max_bytes)?,
            &[],
            StringPlan {
                field,
                maximum: self.max_bytes,
            },
        )?;
        Rc::get_mut(&mut encoder.data)
            .expect("newly prepared encoder")
            .exact_string_size = true;
        Ok(encoder)
    }
}

struct StringPlan {
    field: FieldHandle,
    maximum: usize,
}

impl EncoderPlan for StringPlan {
    fn preflight(&self, input: RecordView<'_>) -> Result<(), Error> {
        if input.bytes(&self.field)?.len() > self.maximum {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "string exceeds declared byte length",
            ));
        }
        Ok(())
    }

    fn encode(&self, input: RecordView<'_>, output: &mut EncodeContext<'_>) -> Result<(), Error> {
        let value = input.bytes(&self.field)?;
        let (prefix, length) = wire_string::prefix(value.len());
        output.write_bytes(&prefix[..length])?;
        output.write_bytes(value)
    }
}
