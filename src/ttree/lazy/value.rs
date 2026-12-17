use super::*;
use crate::{PrimitiveSlice, RecordView, ScalarValue, TLorentzVector, TObject, TVector2, TVector3};

pub(super) enum Value {
    Scalar(ScalarValue),
    Batch(EventBatch, Option<usize>),
    Object(crate::decoder::clones::SlotValue),
}

impl Value {
    pub fn values(&self) -> Result<PrimitiveSlice<'_>, Error> {
        match self {
            Self::Scalar(s) => Ok(s.as_slice()),
            Self::Object(_) => Err(invalid("expected a primitive field")),
            Self::Batch(batch, index) => {
                let field = batch.field();
                let column = batch.column(field)?;
                let bounds = || invalid("array index out of bounds");
                match field.shape() {
                    Some(Shape::Primitive(_)) if index.is_none() => column.as_primitive(),
                    Some(Shape::FixedArray(_)) => {
                        let array = column.as_fixed_array()?.row(0)?;
                        let Some(i) = index else {
                            return Ok(array.values());
                        };
                        let outer = array.dimensions()[0];
                        if *i >= outer {
                            return Err(bounds());
                        }
                        let width = array.values().len() / outer;
                        Ok(array.values().range(i * width..(i + 1) * width))
                    }
                    Some(Shape::Sequence) => {
                        let sequence = column.as_primitive_sequence()?.row(0)?;
                        match index {
                            Some(i) => sequence.element(*i).ok_or_else(bounds),
                            None => Ok(sequence.values()),
                        }
                    }
                    _ => Err(invalid("expected a primitive field")),
                }
            }
        }
    }

    pub fn scalar(&self) -> Result<ScalarValue, Error> {
        if let Self::Scalar(value) = self {
            return Ok(*value);
        }
        let values = self.values()?;
        if values.len() != 1 {
            return Err(invalid("expected a single scalar"));
        }
        Ok(values.get(0).expect("one scalar"))
    }

    pub fn index(&self) -> Result<usize, Error> {
        use ScalarValue::*;
        let i = match self.scalar()? {
            U8(v) => v as i128,
            U16(v) => v as i128,
            U32(v) => v as i128,
            U64(v) => v as i128,
            I8(v) => v as i128,
            I16(v) => v as i128,
            I32(v) => v as i128,
            I64(v) => v as i128,
            _ => return Err(invalid("expected an integer index")),
        };
        usize::try_from(i).map_err(|_| invalid("negative or oversized collection index"))
    }

    pub fn record(&self) -> Result<RecordView<'_>, Error> {
        match self {
            Self::Object(crate::decoder::clones::SlotValue::Record(object)) => Ok(object.record()),
            Self::Batch(batch, index) => {
                let field = batch.field();
                let column = batch.column(field)?;
                if let Some(i) = index {
                    let elements = if field.shape() == Some(Shape::Sequence) {
                        column.as_sequence()?.row(0)?
                    } else {
                        let record = column.as_record()?.row(0)?;
                        let elements = record
                            .field_named(b"elements")?
                            .ok_or_else(|| invalid("missing collection elements"))?;
                        record.sequence(&elements)?
                    };
                    elements.row(*i)
                } else {
                    column.as_record()?.row(0)
                }
            }
            _ => Err(invalid("expected a record")),
        }
    }
}

/// Conversion for `LazyRow::get`. Implement `from_record` to read a user type
/// from a structural record. Primitive conversions require an exact type match.
pub trait TreeValue: Sized {
    /// Convert a value from a scalar branch.
    fn from_scalar(_value: ScalarValue) -> Result<Self, Error> {
        Err(invalid("unexpected scalar type"))
    }
    /// Convert an object or an element selected from a collection.
    fn from_record(_record: RecordView<'_>) -> Result<Self, Error> {
        Err(invalid("unexpected record type"))
    }
}
macro_rules! primitive {
    ($($rust:ty => $variant:ident),* $(,)?) => {$(
        impl TreeValue for $rust {
            fn from_scalar(value: ScalarValue) -> Result<Self, Error> {
                match value {
                    ScalarValue::$variant(v) => Ok(v),
                    _ => Err(invalid("scalar type mismatch")),
                }
            }
        }
    )*};
}
primitive! {
    bool => Bool,
    u8 => U8, i8 => I8,
    u16 => U16, i16 => I16,
    u32 => U32, i32 => I32,
    u64 => U64, i64 => I64,
    f32 => F32, f64 => F64,
}

fn child<'a>(r: RecordView<'a>, name: &[u8]) -> Result<RecordView<'a>, Error> {
    r.record(
        &r.field_named(name)?
            .ok_or_else(|| invalid("missing record member").with_field_name(name))?,
    )
}
impl TreeValue for TObject {
    fn from_record(r: RecordView<'_>) -> Result<Self, Error> {
        Ok(Self {
            unique_id: r.get("fUniqueID")?,
            status_bits: r.get::<u32>("fBits")? & !crate::objects::binding::LIFETIME_BITS,
        })
    }
}
impl TreeValue for TVector2 {
    fn from_record(r: RecordView<'_>) -> Result<Self, Error> {
        Ok(Self {
            object: TObject::from_record(child(r, b"TObject")?)?,
            x: r.get("fX")?,
            y: r.get("fY")?,
        })
    }
}
impl TreeValue for TVector3 {
    fn from_record(r: RecordView<'_>) -> Result<Self, Error> {
        Ok(Self {
            object: TObject::from_record(child(r, b"TObject")?)?,
            x: r.get("fX")?,
            y: r.get("fY")?,
            z: r.get("fZ")?,
        })
    }
}
impl TreeValue for TLorentzVector {
    fn from_record(r: RecordView<'_>) -> Result<Self, Error> {
        Ok(Self {
            object: TObject::from_record(child(r, b"TObject")?)?,
            momentum: TVector3::from_record(child(r, b"fP")?)?,
            energy: r.get("fE")?,
        })
    }
}

// Keep record traversal in the structural value API. A literal dotted name
// still identifies one field, as it does on ScanRow.
pub(super) fn get<T: TreeValue>(
    value: &Value,
    shape: Option<Shape>,
    mut path: impl Iterator<Item = impl AsRef<[u8]>>,
) -> Result<T, Error> {
    if let Value::Object(crate::decoder::clones::SlotValue::Scalar(s)) = value {
        return T::from_scalar(*s);
    }
    let mut next = path.next();
    if next.is_none() && matches!(shape, Some(Shape::Primitive(_))) {
        return T::from_scalar(value.scalar()?);
    }
    let mut record = value.record()?;
    while let Some(name) = next {
        let name = name.as_ref();
        let field = record
            .field_named(name)?
            .ok_or_else(|| invalid("unknown object member").with_field_name(name))?;
        next = path.next();
        if next.is_none() && matches!(field.shape(), Some(Shape::Primitive(_))) {
            return T::from_scalar(record.scalar(&field)?);
        }
        record = record.record(&field)?;
    }
    T::from_record(record)
}
