use super::*;
use crate::objects::{
    NumericMember,
    conventional::{Bound, Member, Plan},
};

pub(super) struct Conventional;
impl EncoderRegistry {
    /// Install the conventional counted objectwise encoder for a declared
    /// class. The caller supplies an exact dictionary and embedded child
    /// versions. Required children use the same registry and owner budget.
    pub fn register_conventional(
        &mut self,
        declaration: &'static ClassDeclaration,
        objects: &'static [ObjectMemberVersion],
        policy: RegistrationPolicy,
    ) -> Result<(), Error> {
        self.register_declared(declaration, objects, Rc::new(Conventional), policy)
    }
}

impl EncoderFactory for Conventional {
    fn prepare(&self, request: &EncodeRequest<'_>) -> Result<PreparedEncoder, Error> {
        let target = request.target();
        let budget = request.memory_budget();
        let count = target.members().len();
        let mut values = BudgetArray::empty_slots(&budget, count)?;
        let mut capacity = 0usize;
        for (member, slot) in target.members().zip(values.as_mut_slice()) {
            let (value, width) = if let Some(target) = member.child_target() {
                let child = request.prepare_child(target.name, target.version)?;
                let width = child.embedded_capacity();
                (Member::Object(child), width)
            } else {
                let e = member.element;
                let number = NumericMember::from_dictionary(
                    e.type_name,
                    e.type_code,
                    e.size,
                    e.array_len,
                    e.array_dim,
                    e.max_index,
                )
                .filter(|_| e.kind == b"TStreamerBasicType")
                .ok_or_else(|| {
                    request
                        .error(
                            ErrorKind::Unsupported,
                            "unsupported conventional member target",
                        )
                        .with_field_name(e.name)
                })?;
                (Member::Numeric(number), number.bytes)
            };
            capacity = capacity.checked_add(width).ok_or_else(|| {
                request.error(
                    ErrorKind::ResourceLimit,
                    "conventional output capacity overflow",
                )
            })?;
            *slot = Some(value);
        }
        let (schema, plan) = Plan::bind(
            &budget,
            target.name(),
            target.members().map(|m| m.name()),
            values,
            PreparedEncoder::schema,
        )?;
        let children = request.bind_children(
            &schema,
            plan.members().filter_map(|member| match member {
                Bound::Object { codec, .. } => Some(codec),
                _ => None,
            }),
        )?;
        request.finish_bound(
            schema,
            EncoderFraming::Counted,
            EncoderCapabilities::OBJECTWISE,
            capacity,
            children,
            plan,
        )
    }
}

impl EncoderPlan for Plan<PreparedEncoder> {
    fn preflight(&self, input: RecordView<'_>) -> Result<(), Error> {
        for member in self.members() {
            if let Bound::Object { field, codec } = member {
                codec.preflight(input.record(field)?)?;
            }
        }
        Ok(())
    }

    fn encode(&self, input: RecordView<'_>, output: &mut EncodeContext<'_>) -> Result<(), Error> {
        for member in self.members() {
            match member {
                Bound::Object { field, codec } => {
                    debug_assert!(output.check_child(codec, field).is_ok());
                    output.run_child(codec, field, input)?;
                }
                Bound::Numeric { field, bytes } => {
                    input.write_wire(field, output.take(*bytes)?)?;
                }
            }
        }
        Ok(())
    }
}
