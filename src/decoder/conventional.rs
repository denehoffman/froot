use super::*;
use crate::resources::BudgetArray;

enum Value {
    Scalar(PrimitiveType),
    Object(PreparedDecoder),
}

struct Plan {
    values: BudgetArray<Option<Value>>,
    schema: Schema,
}

fn classify(member: &SourceMember<'_>) -> Option<PrimitiveType> {
    match (member.type_code, member.type_name, member.size) {
        (3, b"int", 4) => Some(PrimitiveType::I32),
        (13, b"unsigned int", 4) => Some(PrimitiveType::U32),
        (8, b"double", 8) => Some(PrimitiveType::F64),
        _ => None,
    }
}

pub(super) fn prepare(request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
    let source = request.source();
    let unsupported = || {
        request.error(
            ErrorKind::Unsupported,
            "unqualified conventional member layout",
        )
    };
    if source.basis() != SourceBasis::StreamerInfo || !(1..0x4000).contains(&source.version()) {
        return Err(request.error(
            ErrorKind::Unsupported,
            "unqualified conventional class framing",
        ));
    }
    let budget = request.memory_budget();
    let count = source.members().len();
    if count > 64 {
        return Err(request.error(
            ErrorKind::Unsupported,
            "conventional member inventory exceeds the admitted limit",
        ));
    }
    let mut values = BudgetArray::empty_slots(&budget, count)?;
    for (member, slot) in source.members().zip(values.as_mut_slice()) {
        if member.name.is_empty()
            || member.name.contains(&0)
            || member.array_dim != 0
            || member.array_len != 0
            || member.counter.is_some()
            || (member.stl.is_some() && member.streamer_kind != b"TStreamerSTL")
        {
            return Err(unsupported());
        }
        let value = match member.streamer_kind {
            b"TStreamerBasicType" if member.base_version.is_none() => {
                Value::Scalar(classify(&member).ok_or_else(unsupported)?)
            }
            b"TStreamerBase"
                if member.type_name == b"BASE"
                    && (member.type_code == 0
                        || (member.type_code == 66 && member.name == b"TObject")) =>
            {
                let version = member
                    .base_version
                    .filter(|version| *version != 0)
                    .ok_or_else(unsupported)?;
                let child = request.prepare_child(member.name, Some(version))?;
                if member
                    .base_checksum
                    .is_some_and(|checksum| child.source_class().checksum() != Some(checksum))
                {
                    return Err(request.error(
                        ErrorKind::Unsupported,
                        "conventional base checksum differs from catalog",
                    ));
                }
                Value::Object(child)
            }
            b"TStreamerSTL" if member.base_version.is_none() => {
                let profile = crate::vector::VectorProfile::named(member.type_name)
                    .filter(|profile| {
                        profile.qualified_member(member.type_name, member.type_code, member.stl)
                    })
                    .ok_or_else(unsupported)?;
                Value::Object(
                    request.prepare_child(profile.name, Some(crate::vector::CLASS_VERSION))?,
                )
            }
            b"TStreamerObject" if member.type_code == 61 && member.base_version.is_none() => {
                // An embedded member carries its version in its frame. Until
                // execution the catalog must identify one unambiguous plan.
                Value::Object(request.prepare_child(member.type_name, None)?)
            }
            _ => return Err(unsupported()),
        };
        *slot = Some(value);
    }
    let mut fields = BudgetArray::filled(
        &budget,
        count,
        RecordField {
            name: b"",
            value: FieldType::Bytes,
        },
        0,
    )?;
    for ((member, value), field) in source
        .members()
        .zip(values.as_slice())
        .zip(fields.as_mut_slice())
    {
        let value = match value.as_ref().expect("prepared conventional member") {
            Value::Scalar(primitive) => FieldType::Primitive(*primitive),
            Value::Object(child) => FieldType::Record(child.schema()),
        };
        *field = RecordField {
            name: member.name,
            value,
        };
    }
    let schema = Schema::record(&budget, source.name(), fields.as_slice())?;
    drop(fields);
    request.finish(
        schema.clone(),
        DecoderFraming::Counted,
        Plan { values, schema },
    )
}

impl DecoderPlan for Plan {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        for (field, value) in self.schema.fields().zip(self.values.as_slice()) {
            match value.as_ref().expect("prepared conventional member") {
                Value::Object(plan) => input.decode_child(plan, field.name(), output)?,
                Value::Scalar(primitive) => {
                    let value = match primitive {
                        PrimitiveType::I32 => ScalarValue::I32(input.read_u32()? as i32),
                        PrimitiveType::U32 => ScalarValue::U32(input.read_u32()?),
                        PrimitiveType::F64 => ScalarValue::F64(input.read_f64()?),
                        _ => unreachable!("qualified conventional scalar"),
                    };
                    output.set(field.name(), value)?;
                }
            }
        }
        Ok(())
    }
}
