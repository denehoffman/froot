use super::*;

#[derive(Clone, Copy)]
pub(super) struct MetadataObject {
    pub name: &'static [u8],
    pub version: u16,
    checksum: u32,
    fields: &'static [&'static [u8]],
    parameter: Option<Parameter>,
}

impl MetadataObject {
    pub const ALL: [Self; 8] = [
        Self {
            name: b"TNamed",
            version: 1,
            checksum: 3753331260,
            fields: &[b"fName", b"fTitle"],
            parameter: None,
        },
        Self {
            name: b"TObjString",
            version: 1,
            checksum: 2626570240,
            fields: &[b"fString"],
            parameter: None,
        },
        Self::parameter(
            b"TParameter<bool>",
            3329780652,
            b"bool",
            18,
            PrimitiveType::Bool,
        ),
        Self::parameter(
            b"TParameter<float>",
            1396280242,
            b"float",
            5,
            PrimitiveType::F32,
        ),
        Self::parameter(
            b"TParameter<double>",
            1968899544,
            b"double",
            8,
            PrimitiveType::F64,
        ),
        Self::parameter(
            b"TParameter<int>",
            4270151672,
            b"int",
            3,
            PrimitiveType::I32,
        ),
        Self::parameter(
            b"TParameter<long>",
            2441802020,
            b"long",
            4,
            PrimitiveType::I64,
        ),
        Self::parameter(
            b"TParameter<Long64_t>",
            3647805264,
            b"Long64_t",
            16,
            PrimitiveType::I64,
        ),
    ];

    const fn parameter(
        name: &'static [u8],
        checksum: u32,
        type_name: &'static [u8],
        type_code: u32,
        kind: PrimitiveType,
    ) -> Self {
        Self {
            name,
            version: 2,
            checksum,
            fields: &[b"fName"],
            parameter: Some(Parameter {
                type_name,
                type_code,
                kind,
            }),
        }
    }
}

pub(crate) fn metadata_name_field(class: &[u8]) -> Option<&'static [u8]> {
    MetadataObject::ALL
        .iter()
        .find(|object| object.name == class)
        .map(|object| object.fields[0])
}

#[derive(Clone, Copy)]
struct Parameter {
    type_name: &'static [u8],
    type_code: u32,
    kind: PrimitiveType,
}

impl Parameter {
    fn value(self, member: SourceMember<'_>) -> Option<Numeric> {
        if member.name != b"fVal"
            || member.streamer_kind != b"TStreamerBasicType"
            || member.type_name != self.type_name
            || member.type_code != self.type_code
            || !scalar_member(&member)
        {
            return None;
        }
        let kind = match (self.type_name, member.size) {
            // ROOT's TBufferFile writes eight bytes even for a four-byte Long_t.
            (b"long", 4) => PrimitiveType::I32,
            (_, bytes) if bytes as usize == self.kind.width() => self.kind,
            _ => return None,
        };
        Some(Numeric {
            kind,
            wire_kind: self.kind,
        })
    }
}

#[derive(Clone, Copy)]
struct Numeric {
    kind: PrimitiveType,
    wire_kind: PrimitiveType,
}

impl Numeric {
    fn read(self, wire: &mut crate::wire::Wire<'_>) -> Result<ScalarValue, Error> {
        let start = wire.clone();
        let bytes = wire.take(self.wire_kind.width())?;
        let value = ScalarValue::from_wire(self.wire_kind, bytes)
            .map_err(|error| start.error(error.kind, error.context))?;
        if let (PrimitiveType::I32, ScalarValue::I64(value)) = (self.kind, value) {
            let value = i32::try_from(value)
                .map_err(|_| start.bad("TParameter<long> value exceeds its declared width"))?;
            return Ok(ScalarValue::I32(value));
        }
        Ok(value)
    }
}

fn scalar_member(member: &SourceMember<'_>) -> bool {
    member.array_len == 0
        && member.array_dim == 0
        && member.counter.is_none()
        && member.stl.is_none()
        && member.base_version.is_none()
}

impl DecoderFactory for MetadataObject {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        let source = request.source();
        let mut members = source.members();
        let object = crate::physics::OBJECT_V1;
        let base_matches = members.next().is_some_and(|member| {
            member.name == object.name
                && member.streamer_kind == b"TStreamerBase"
                && member.base_version == Some(object.version)
                && member.type_code == 66
                && member.base_checksum == Some(object.checksum)
        });
        let count_matches =
            members.len() == self.fields.len() + usize::from(self.parameter.is_some());
        let fields_match = self.fields.iter().all(|&name| {
            members.next().is_some_and(|member| {
                member.name == name
                    && member.streamer_kind == b"TStreamerString"
                    && member.type_name == b"TString"
                    && member.type_code == 65
                    && scalar_member(&member)
            })
        });
        let numeric = self
            .parameter
            .and_then(|parameter| parameter.value(members.next()?));
        if source.name() != self.name
            || source.version() != self.version
            || source.checksum() != Some(self.checksum)
            || !base_matches
            || !count_matches
            || !fields_match
            || (self.parameter.is_some() && numeric.is_none())
        {
            return Err(request.error(
                ErrorKind::Unsupported,
                "unqualified metadata object dictionary",
            ));
        }
        let base = request.prepare_child(object.name, Some(object.version))?;
        let base_field = RecordField {
            name: b"TObject",
            value: FieldType::Record(base.schema()),
        };
        let bytes = |name| RecordField {
            name,
            value: FieldType::Bytes,
        };
        let mut fields = [base_field, bytes(self.fields[0]), bytes(b"")];
        if let Some(numeric) = numeric {
            fields[2] = RecordField {
                name: b"fVal",
                value: FieldType::Primitive(numeric.kind),
            };
        } else if let Some(&name) = self.fields.get(1) {
            fields[2] = bytes(name);
        }
        let count = 1 + self.fields.len() + usize::from(numeric.is_some());
        let schema = Schema::record(&request.memory_budget(), self.name, &fields[..count])?;
        request.finish(
            schema,
            DecoderFraming::Counted,
            Plan {
                base,
                fields: self.fields,
                numeric,
            },
        )
    }
}

struct Plan {
    base: PreparedDecoder,
    fields: &'static [&'static [u8]],
    numeric: Option<Numeric>,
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
        if let Some(numeric) = self.numeric {
            output.set(b"fVal", numeric.read(&mut input.wire)?)?;
        }
        Ok(())
    }
}
