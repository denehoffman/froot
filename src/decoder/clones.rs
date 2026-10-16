use super::*;

pub(crate) struct Selector {
    pub name: BudgetBuffer,
    pub version: u16,
}
fn class_selector<'a>(wire: &Wire<'_>, bytes: &'a [u8]) -> Result<(&'a [u8], u16), Error> {
    let split = bytes
        .iter()
        .rposition(|&byte| byte == b';')
        .ok_or_else(|| wire.bad("missing contained class version"))?;
    let (name, version) = bytes.split_at(split);
    if name.is_empty() || name.contains(&0) || version.len() == 1 {
        return Err(wire.bad("invalid contained class selector"));
    }
    let mut value = 0u16;
    for &digit in &version[1..] {
        if !digit.is_ascii_digit() {
            return Err(wire.bad("invalid contained class version"));
        }
        value = value
            .checked_mul(10)
            .and_then(|value| value.checked_add((digit - b'0') as u16))
            .ok_or_else(|| wire.bad("contained class version overflow"))?;
    }
    Ok((name, value))
}
fn status(wire: &Wire<'_>) -> Result<(), Error> {
    let mut base = wire.clone();
    base.tobject()?;
    let mut bits = wire.clone();
    bits.take(6)?;
    if bits.u32()? & (1 << 12) != 0 {
        return Err(bits.unsupported("memberwise TClonesArray bypass transport"));
    }
    Ok(())
}
pub(crate) fn selector(
    class: &[u8],
    wire: &Wire<'_>,
    budget: &MemoryBudget,
) -> Result<Option<Selector>, Error> {
    if class != b"TClonesArray" {
        return Ok(None);
    }
    let mut wire = wire.clone();
    let mut body = wire.frame(4)?;
    status(&body)?;
    body.tobject()?;
    body.string()?;
    let bytes = body.string()?;
    let (name, version) = class_selector(&body, bytes)?;
    let mut owned = budget.allocate_buffer(name.len())?;
    owned.as_mut_slice().copy_from_slice(name);
    Ok(Some(Selector {
        name: owned,
        version,
    }))
}
pub(super) struct Clones;
struct Plan {
    base: PreparedDecoder,
    element: PreparedDecoder,
}
impl DecoderFactory for Clones {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        if request.source().checksum() != Some(0xb6c0ca63) {
            return Err(request.error(
                ErrorKind::Unsupported,
                "unqualified TClonesArray declaration",
            ));
        }
        let element = request.element_class().ok_or_else(|| {
            request.error(
                ErrorKind::Unsupported,
                "collection element class requires serialized header evidence",
            )
        })?;
        let element = request.prepare_child(element.name(), Some(element.version()))?;
        let base = request.prepare_child(b"TObject", Some(1))?;
        let schema = Schema::record(
            &request.memory_budget(),
            b"TClonesArray",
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
                    value: FieldType::Sequence(element.schema()),
                },
            ],
        )?;
        request.finish(schema, DecoderFraming::Counted, Plan { base, element })
    }
}
impl DecoderPlan for Plan {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        status(&input.wire)?;
        input.decode_child(&self.base, b"TObject", output)?;
        let name = input.wire.string()?;
        output.set_bytes(b"name", name)?;
        let bytes = input.wire.string()?;
        let (name, version) = class_selector(&input.wire, bytes)?;
        if name != self.element.source_class().name()
            || version != self.element.source_class().version()
        {
            return Err(input.error(
                ErrorKind::Unsupported,
                "contained class differs from prepared sequence decoder",
            ));
        }
        let len = input.wire.count()?;
        let lower = input.wire.u32()? as i32;
        if len > input.wire.remaining() || lower as i64 + len as i64 > i32::MAX as i64 {
            return Err(input.error(ErrorKind::Malformed, "invalid collection extent"));
        }
        output.set(b"lower_bound", ScalarValue::I32(lower))?;
        let mut sequence = output.sequence(b"elements", len)?;
        let mut decoder = input.bind_sequence(&self.element, &mut sequence)?;
        for index in 0..len {
            match input.wire.u8()? {
                1 => decoder.decode(input, index)?,
                0 => {
                    return Err(input.error(
                        ErrorKind::Unsupported,
                        "sparse TClonesArray requires optional slots",
                    ));
                }
                _ => {
                    return Err(
                        input.error(ErrorKind::Malformed, "invalid collection presence flag")
                    );
                }
            }
        }
        Ok(())
    }
}
