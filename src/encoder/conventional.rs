use super::*;
use crate::resources::BudgetArray;

struct Conventional;
enum Value {
    Scalar(PrimitiveType),
    Object(PreparedEncoder),
}
struct Plan {
    values: BudgetArray<Option<Value>>,
    schema: Schema,
}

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
        let mut children = [None, None];
        let mut capacity = 0usize;
        let mut next_child = 0;
        for (member, slot) in target.members().zip(values.as_mut_slice()) {
            let (value, width) = if let Some(target) = member.child_target() {
                let child = request.prepare_child(target.name, target.version)?;
                let width = child.embedded_capacity();
                let bound = children.get_mut(next_child).ok_or_else(|| {
                    request.error(
                        ErrorKind::Unsupported,
                        "too many conventional child targets",
                    )
                })?;
                *bound = Some(child.clone());
                next_child += 1;
                (Value::Object(child), width)
            } else {
                let (primitive, width) = match (member.type_code(), member.type_name()) {
                    (3, b"int") => (PrimitiveType::I32, 4),
                    (13, b"unsigned int") => (PrimitiveType::U32, 4),
                    (8, b"double") => (PrimitiveType::F64, 8),
                    _ => {
                        return Err(request.error(
                            ErrorKind::Unsupported,
                            "unqualified conventional member target",
                        ));
                    }
                };
                (Value::Scalar(primitive), width)
            };
            capacity = capacity.checked_add(width).ok_or_else(|| {
                request.error(
                    ErrorKind::ResourceLimit,
                    "conventional output capacity overflow",
                )
            })?;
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
        for ((member, value), field) in target
            .members()
            .zip(values.as_slice())
            .zip(fields.as_mut_slice())
        {
            let value = match value.as_ref().expect("prepared conventional target") {
                Value::Scalar(primitive) => FieldType::Primitive(*primitive),
                Value::Object(child) => FieldType::Record(child.schema()),
            };
            *field = RecordField {
                name: member.name(),
                value,
            };
        }
        let schema = Schema::record(&budget, target.name(), fields.as_slice())?;
        drop(fields);
        let plan = Plan {
            schema: schema.clone(),
            values,
        };
        let framing = EncoderFraming::Counted;
        let capabilities = EncoderCapabilities::OBJECTWISE;
        match children {
            [None, None] => request.finish(schema, framing, capabilities, capacity, &[], plan),
            [Some(child), None] => {
                request.finish(schema, framing, capabilities, capacity, &[child], plan)
            }
            [Some(first), Some(second)] => request.finish(
                schema,
                framing,
                capabilities,
                capacity,
                &[first, second],
                plan,
            ),
            [None, Some(_)] => unreachable!("child targets are prepared in declaration order"),
        }
    }
}

impl EncoderPlan for Plan {
    fn preflight(&self, input: RecordView<'_>) -> Result<(), Error> {
        for (field, value) in self.schema.fields().zip(self.values.as_slice()) {
            if let Some(Value::Object(child)) = value {
                child.preflight(input.record(&field)?)?;
            }
        }
        Ok(())
    }

    fn encode(&self, input: RecordView<'_>, output: &mut EncodeContext<'_>) -> Result<(), Error> {
        for (field, value) in self.schema.fields().zip(self.values.as_slice()) {
            match value.as_ref().expect("prepared conventional target") {
                Value::Object(child) => output.encode_child(child, &field, input)?,
                Value::Scalar(PrimitiveType::I32) => output.write_u32(input.i32(&field)? as u32)?,
                Value::Scalar(PrimitiveType::U32) => output.write_u32(input.u32(&field)?)?,
                Value::Scalar(PrimitiveType::F64) => output.write_f64(input.f64(&field)?)?,
                Value::Scalar(_) => unreachable!("qualified conventional scalar"),
            }
        }
        Ok(())
    }
}
