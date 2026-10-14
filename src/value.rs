use crate::resources::BudgetArray;
use crate::{
    Error, ErrorKind, FieldHandle, MemoryBudget, PrimitiveType, Reservation, Schema, SourceClass,
};
use std::rc::Rc;

/// Native logical scalars; ordinary float bits are preserved without conversion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScalarValue {
    I32(i32),
    U32(u32),
    F64(f64),
}
impl ScalarValue {
    fn kind(self) -> PrimitiveType {
        match self {
            Self::I32(_) => PrimitiveType::I32,
            Self::U32(_) => PrimitiveType::U32,
            Self::F64(_) => PrimitiveType::F64,
        }
    }
}
#[derive(Clone, Copy)]
pub(crate) struct Slot {
    assigned: bool,
    value: ScalarValue,
}

/// Checked working storage. Partial codec output is never a loaded value.
pub struct RecordBuilder<'a> {
    schema: &'a Schema,
    node: usize,
    slots: &'a mut [Slot],
}
impl<'a> RecordBuilder<'a> {
    pub(crate) fn new(schema: &'a Schema, slots: &'a mut [Slot]) -> Self {
        Self {
            schema,
            node: 0,
            slots,
        }
    }
    pub fn field_named(&self, name: &[u8]) -> Result<FieldHandle, Error> {
        self.schema
            .fields_for(self.node)
            .find(|f| f.name() == name)
            .ok_or_else(|| invalid("missing record builder field"))
    }
    pub(crate) fn compatible(&self, schema: &Schema) -> bool {
        fn equal(left: crate::Fields, right: crate::Fields, depth: usize) -> bool {
            if depth > 64 || left.len() != right.len() {
                return false;
            }
            left.zip(right).all(|(a, b)| {
                a.name() == b.name()
                    && a.shape() == b.shape()
                    && match (a.children(), b.children()) {
                        (Some(a), Some(b)) => equal(a, b, depth + 1),
                        (None, None) => true,
                        _ => false,
                    }
            })
        }
        equal(self.schema.fields_for(self.node), schema.fields(), 0)
    }
    pub fn set(&mut self, name: &[u8], value: ScalarValue) -> Result<(), Error> {
        let field = self.field_named(name)?;
        if self.schema.primitive_at(field.index) != Some(value.kind()) {
            return Err(invalid("record primitive type mismatch"));
        }
        let slot = &mut self.slots[field.index];
        if slot.assigned {
            return Err(invalid("duplicate record field assignment"));
        }
        slot.value = value;
        slot.assigned = true;
        Ok(())
    }
    pub fn record(&mut self, name: &[u8]) -> Result<RecordBuilder<'_>, Error> {
        let field = self.field_named(name)?;
        let node = self
            .schema
            .child(field.index)
            .ok_or_else(|| invalid("record builder requires a record field"))?;
        if self.slots[field.index].assigned {
            return Err(invalid("duplicate record assignment"));
        }
        self.slots[field.index].assigned = true;
        Ok(RecordBuilder {
            schema: self.schema,
            node,
            slots: self.slots,
        })
    }
}
pub(crate) fn slots(budget: &MemoryBudget, schema: &Schema) -> Result<BudgetArray<Slot>, Error> {
    BudgetArray::filled(
        budget,
        schema.field_count(),
        Slot {
            assigned: false,
            value: ScalarValue::I32(0),
        },
        0,
    )
}
pub(crate) fn validate(slots: &BudgetArray<Slot>) -> Result<(), Error> {
    if slots.as_slice().iter().any(|slot| !slot.assigned) {
        return Err(invalid("missing required record value"));
    }
    Ok(())
}
struct ObjectData {
    schema: Schema,
    source: SourceClass,
    slots: BudgetArray<Slot>,
    _charge: Reservation,
}
/// An immutable standalone value. It retains its schema, source evidence and
/// charged storage, without retaining a source or inventing event coordinates.
#[derive(Clone)]
pub struct LoadedObject {
    data: Rc<ObjectData>,
}
impl LoadedObject {
    pub(crate) fn new(
        schema: Schema,
        source: SourceClass,
        slots: BudgetArray<Slot>,
        charge: Reservation,
    ) -> Self {
        Self {
            data: Rc::new(ObjectData {
                schema,
                source,
                slots,
                _charge: charge,
            }),
        }
    }
    pub(crate) fn control_bytes() -> u64 {
        (std::mem::size_of::<ObjectData>() + 2 * std::mem::size_of::<usize>()) as u64
    }
    pub fn schema(&self) -> &Schema {
        &self.data.schema
    }
    pub fn source_class(&self) -> &SourceClass {
        &self.data.source
    }
    pub fn record(&self) -> RecordView<'_> {
        RecordView {
            schema: &self.data.schema,
            slots: self.data.slots.as_slice(),
            node: 0,
        }
    }
}
/// Borrowed access over loaded storage. All fallible I/O precedes publication.
#[derive(Clone, Copy)]
pub struct RecordView<'a> {
    schema: &'a Schema,
    slots: &'a [Slot],
    node: usize,
}
impl<'a> RecordView<'a> {
    pub fn fields(&self) -> crate::Fields {
        self.schema.fields_for(self.node)
    }
    pub fn field_named(&self, name: &[u8]) -> Result<Option<FieldHandle>, Error> {
        Ok(self.fields().find(|f| f.name() == name))
    }
    fn check(&self, field: &FieldHandle) -> Result<(), Error> {
        if !self.schema.contains(self.node, field) {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "foreign field or wrong record scope",
                0,
                0,
            ));
        }
        Ok(())
    }
    pub fn record(&self, field: &FieldHandle) -> Result<Self, Error> {
        self.check(field)?;
        let node = self
            .schema
            .child(field.index)
            .ok_or_else(|| invalid("value is not a record"))?;
        Ok(Self {
            schema: self.schema,
            slots: self.slots,
            node,
        })
    }
    pub fn scalar(&self, field: &FieldHandle) -> Result<ScalarValue, Error> {
        self.check(field)?;
        if self.schema.primitive_at(field.index).is_none() {
            return Err(invalid("value is not a primitive"));
        }
        Ok(self.slots[field.index].value)
    }
    pub fn f64(&self, field: &FieldHandle) -> Result<f64, Error> {
        match self.scalar(field)? {
            ScalarValue::F64(v) => Ok(v),
            _ => Err(invalid("value is not f64")),
        }
    }
    pub fn u32(&self, field: &FieldHandle) -> Result<u32, Error> {
        match self.scalar(field)? {
            ScalarValue::U32(v) => Ok(v),
            _ => Err(invalid("value is not u32")),
        }
    }
}
/// Manual Rust view mapping. The returned view borrows loaded storage, not a
/// temporary mapping binding. Mapping does not select a wire representation.
pub trait ValueMapping {
    type View<'a>;
    fn view<'a>(&self, value: RecordView<'a>) -> Result<Self::View<'a>, Error>;
}
fn invalid(context: &'static str) -> Error {
    Error::new(ErrorKind::InvalidRequest, context, 0, 0)
}
