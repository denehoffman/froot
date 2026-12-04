use super::*;

#[derive(Clone, Copy)]
pub(super) struct MetadataObject {
    pub name: &'static [u8],
    checksum: u32,
    fields: &'static [&'static [u8]],
}

impl MetadataObject {
    pub const ALL: [Self; 2] = [
        Self {
            name: b"TNamed",
            checksum: 3753331260,
            fields: &[b"fName", b"fTitle"],
        },
        Self {
            name: b"TObjString",
            checksum: 2626570240,
            fields: &[b"fString"],
        },
    ];

    pub fn handles(name: &[u8]) -> bool {
        Self::ALL.iter().any(|metadata| metadata.name == name)
    }
}

impl DecoderFactory for MetadataObject {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        let source = request.source();
        let mut members = source.members();
        let base_matches = members.next().is_some_and(|member| {
            member.name == b"TObject"
                && member.streamer_kind == b"TStreamerBase"
                && member.base_version == Some(1)
                && member.type_code == 66
                && member.base_checksum == Some(2417737773)
        });
        let fields_match = members.len() == self.fields.len()
            && members.zip(self.fields).all(|(member, name)| {
                member.name == *name
                    && member.streamer_kind == b"TStreamerString"
                    && member.type_name == b"TString"
                    && member.type_code == 65
                    && member.array_len == 0
                    && member.array_dim == 0
            });
        if source.name() != self.name
            || source.version() != 1
            || source.checksum() != Some(self.checksum)
            || !base_matches
            || !fields_match
        {
            return Err(request.error(
                ErrorKind::Unsupported,
                "unqualified metadata object dictionary",
            ));
        }
        let base = request.prepare_child(b"TObject", Some(1))?;
        let base_field = RecordField {
            name: b"TObject",
            value: FieldType::Record(base.schema()),
        };
        let bytes = |name| RecordField {
            name,
            value: FieldType::Bytes,
        };
        let schema = if self.name == b"TNamed" {
            Schema::record(
                &request.memory_budget(),
                self.name,
                &[base_field, bytes(b"fName"), bytes(b"fTitle")],
            )?
        } else {
            Schema::record(
                &request.memory_budget(),
                self.name,
                &[base_field, bytes(b"fString")],
            )?
        };
        request.finish(
            schema,
            DecoderFraming::Counted,
            Plan {
                base,
                fields: self.fields,
            },
        )
    }
}

struct Plan {
    base: PreparedDecoder,
    fields: &'static [&'static [u8]],
}

impl DecoderPlan for Plan {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        input.decode_child(&self.base, b"TObject", output)?;
        for name in self.fields {
            output.set_bytes(name, crate::strings::read_value(&mut input.wire)?)?;
        }
        Ok(())
    }
}
