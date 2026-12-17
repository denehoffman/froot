use super::*;
use crate::objects::{
    NumericMember,
    conventional::{Bound, Member, Plan},
};
use crate::resources::BudgetArray;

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
            || (member.streamer_kind != b"TStreamerBasicType"
                && (member.array_dim != 0 || member.array_len != 0))
            || member.counter.is_some()
            || (member.stl.is_some() && member.streamer_kind != b"TStreamerSTL")
        {
            return Err(unsupported());
        }
        let value = match member.streamer_kind {
            b"TStreamerBasicType" if member.base_version.is_none() => Member::Numeric(
                NumericMember::from_dictionary(
                    member.type_name,
                    member.type_code,
                    member.size,
                    member.array_len,
                    member.array_dim,
                    member.max_index,
                )
                .ok_or_else(|| unsupported().with_field_name(member.name))?,
            ),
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
                Member::Object(child)
            }
            b"TStreamerSTL" if member.base_version.is_none() => {
                let profile = crate::vector::VectorProfile::named(member.type_name)
                    .filter(|profile| {
                        profile.qualified_member(member.type_name, member.type_code, member.stl)
                    })
                    .ok_or_else(unsupported)?;
                Member::Object(
                    request.prepare_child(profile.name, Some(crate::vector::CLASS_VERSION))?,
                )
            }
            b"TStreamerObject" if member.type_code == 61 && member.base_version.is_none() => {
                // An embedded member carries its version in its frame. Until
                // execution the catalog must identify one unambiguous plan.
                Member::Object(request.prepare_child(member.type_name, None)?)
            }
            _ => return Err(unsupported()),
        };
        *slot = Some(value);
    }
    let (schema, plan) = Plan::bind(
        &budget,
        source.name(),
        source.members().map(|m| m.name),
        values,
        PreparedDecoder::schema,
    )?;
    request.finish(schema, DecoderFraming::Counted, plan)
}

impl DecoderPlan for Plan<PreparedDecoder> {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        for member in self.members() {
            match member {
                Bound::Object { field, codec } => {
                    let mut child = output.record_at(field.index)?;
                    debug_assert!(child.compatible(codec.schema()));
                    input.run_child(codec, &mut child)?;
                }
                Bound::Numeric { field, bytes } => {
                    output.set_wire_at(field.index, input.read_bytes(*bytes)?)?;
                }
            }
        }
        Ok(())
    }
}

impl PreparedDecoder {
    /// Read one scalar without constructing a record. Only step over members
    /// whose framing is known from the bound plan. A custom unframed streamer
    /// requires the ordinary record decoder.
    pub(super) fn inline_member(
        &self,
        mut wire: Wire<'_>,
        name: &[u8],
    ) -> Result<Option<ScalarValue>, Error> {
        let Some(plan) = self.plan::<Plan<PreparedDecoder>>() else {
            return Ok(None);
        };
        let mut body = wire.frame(self.source_class().version())?;
        wire.finish()?;
        let mut value = None;
        for member in plan.members() {
            match member {
                Bound::Numeric { field, bytes } => {
                    let raw = body.take(*bytes)?;
                    if field.name() == name
                        && let Some(crate::Shape::Primitive(kind)) = field.shape()
                    {
                        if raw.len() != kind.width() {
                            return Ok(None);
                        }
                        value = Some(ScalarValue::from_wire(kind, raw)?);
                    }
                }
                Bound::Object { codec, .. } if codec.data.framing == DecoderFraming::Counted => {
                    body.frame(codec.source_class().version())?;
                }
                Bound::Object { codec, .. } if codec.plan::<ObjectBase>().is_some() => {
                    body.tobject()?
                }
                _ => return Ok(None),
            }
        }
        body.finish()?;
        Ok(value)
    }
}
