//! Bind the declared order once for counted, objectwise records. Reading and
//! writing share the field layout and prepare separate child codecs.
use super::NumericMember;
use crate::resources::BudgetArray;
use crate::{Error, FieldHandle, FieldType, MemoryBudget, RecordField, Schema};

pub(crate) enum Member<C> {
    Numeric(NumericMember),
    Object(C),
}

pub(crate) enum Bound<C> {
    Numeric { field: FieldHandle, bytes: usize },
    Object { field: FieldHandle, codec: C },
}

pub(crate) struct Plan<C> {
    members: BudgetArray<Option<Bound<C>>>,
}

impl<C> Plan<C> {
    pub(crate) fn bind<'a>(
        budget: &MemoryBudget,
        name: &[u8],
        names: impl ExactSizeIterator<Item = &'a [u8]>,
        mut values: BudgetArray<Option<Member<C>>>,
        schema_for: impl Fn(&C) -> &Schema,
    ) -> Result<(Schema, Self), Error> {
        let count = values.as_slice().len();
        debug_assert_eq!(names.len(), count);
        let mut fields = BudgetArray::filled(
            budget,
            count,
            RecordField {
                name: b"",
                value: FieldType::Bytes,
            },
            0,
        )?;
        for ((name, value), field) in names.zip(values.as_slice()).zip(fields.as_mut_slice()) {
            let value = match value.as_ref().expect("prepared member") {
                Member::Numeric(layout) => layout.field_type(),
                Member::Object(child) => FieldType::Record(schema_for(child)),
            };
            *field = RecordField { name, value };
        }
        let schema = Schema::record(budget, name, fields.as_slice())?;
        drop(fields);
        let mut members = BudgetArray::empty_slots(budget, count)?;
        for ((field, value), slot) in schema
            .fields()
            .zip(values.as_mut_slice())
            .zip(members.as_mut_slice())
        {
            *slot = Some(match value.take().expect("prepared member") {
                Member::Numeric(layout) => Bound::Numeric {
                    field,
                    bytes: layout.bytes,
                },
                Member::Object(codec) => Bound::Object { field, codec },
            });
        }
        Ok((schema, Self { members }))
    }

    #[inline]
    pub(crate) fn members(&self) -> impl Iterator<Item = &Bound<C>> + Clone {
        self.members.as_slice().iter().flatten()
    }
}
