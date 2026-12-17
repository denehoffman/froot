use crate::resources::BudgetArray;
use crate::{Error, ErrorKind, MemoryBudget, PrimitiveType};
use std::ops::Range;

/// A native logical scalar. Floating-point values retain their stored bits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScalarValue {
    Bool(bool),
    I8(i8),
    U8(u8),
    I16(i16),
    U16(u16),
    I32(i32),
    U32(u32),
    I64(i64),
    U64(u64),
    F32(f32),
    F64(f64),
}
impl ScalarValue {
    pub(crate) fn as_slice(&self) -> PrimitiveSlice<'_> {
        match self {
            Self::Bool(v) => PrimitiveSlice::Bool(std::slice::from_ref(v)),
            Self::I8(v) => PrimitiveSlice::I8(std::slice::from_ref(v)),
            Self::I16(v) => PrimitiveSlice::I16(std::slice::from_ref(v)),
            Self::I32(v) => PrimitiveSlice::I32(std::slice::from_ref(v)),
            Self::I64(v) => PrimitiveSlice::I64(std::slice::from_ref(v)),
            Self::U8(v) => PrimitiveSlice::U8(std::slice::from_ref(v)),
            Self::U16(v) => PrimitiveSlice::U16(std::slice::from_ref(v)),
            Self::U32(v) => PrimitiveSlice::U32(std::slice::from_ref(v)),
            Self::U64(v) => PrimitiveSlice::U64(std::slice::from_ref(v)),
            Self::F32(v) => PrimitiveSlice::F32(std::slice::from_ref(v)),
            Self::F64(v) => PrimitiveSlice::F64(std::slice::from_ref(v)),
        }
    }
    pub(crate) fn from_wire(kind: PrimitiveType, bytes: &[u8]) -> Result<Self, Error> {
        Ok(match kind {
            PrimitiveType::Bool => Self::Bool(match bytes[0] {
                0 => false,
                1 => true,
                _ => {
                    return Err(Error::codec(
                        ErrorKind::Malformed,
                        "invalid Boolean leaf byte",
                    ));
                }
            }),
            PrimitiveType::I8 => Self::I8(i8::from_be_bytes(
                bytes.try_into().expect("primitive width"),
            )),
            PrimitiveType::U8 => Self::U8(u8::from_be_bytes(
                bytes.try_into().expect("primitive width"),
            )),
            PrimitiveType::I16 => Self::I16(i16::from_be_bytes(
                bytes.try_into().expect("primitive width"),
            )),
            PrimitiveType::U16 => Self::U16(u16::from_be_bytes(
                bytes.try_into().expect("primitive width"),
            )),
            PrimitiveType::I32 => Self::I32(i32::from_be_bytes(
                bytes.try_into().expect("primitive width"),
            )),
            PrimitiveType::U32 => Self::U32(u32::from_be_bytes(
                bytes.try_into().expect("primitive width"),
            )),
            PrimitiveType::I64 => Self::I64(i64::from_be_bytes(
                bytes.try_into().expect("primitive width"),
            )),
            PrimitiveType::U64 => Self::U64(u64::from_be_bytes(
                bytes.try_into().expect("primitive width"),
            )),
            PrimitiveType::F32 => Self::F32(f32::from_be_bytes(
                bytes.try_into().expect("primitive width"),
            )),
            PrimitiveType::F64 => Self::F64(f64::from_be_bytes(
                bytes.try_into().expect("primitive width"),
            )),
        })
    }
    pub(crate) fn write_wire(self, bytes: &mut [u8]) {
        match self {
            Self::Bool(value) => bytes[0] = u8::from(value),
            Self::I8(value) => bytes.copy_from_slice(&value.to_be_bytes()),
            Self::U8(value) => bytes.copy_from_slice(&value.to_be_bytes()),
            Self::I16(value) => bytes.copy_from_slice(&value.to_be_bytes()),
            Self::U16(value) => bytes.copy_from_slice(&value.to_be_bytes()),
            Self::I32(value) => bytes.copy_from_slice(&value.to_be_bytes()),
            Self::U32(value) => bytes.copy_from_slice(&value.to_be_bytes()),
            Self::I64(value) => bytes.copy_from_slice(&value.to_be_bytes()),
            Self::U64(value) => bytes.copy_from_slice(&value.to_be_bytes()),
            Self::F32(value) => bytes.copy_from_slice(&value.to_be_bytes()),
            Self::F64(value) => bytes.copy_from_slice(&value.to_be_bytes()),
        }
    }
    pub fn kind(self) -> PrimitiveType {
        match self {
            Self::Bool(_) => PrimitiveType::Bool,
            Self::I8(_) => PrimitiveType::I8,
            Self::U8(_) => PrimitiveType::U8,
            Self::I16(_) => PrimitiveType::I16,
            Self::U16(_) => PrimitiveType::U16,
            Self::I32(_) => PrimitiveType::I32,
            Self::U32(_) => PrimitiveType::U32,
            Self::I64(_) => PrimitiveType::I64,
            Self::U64(_) => PrimitiveType::U64,
            Self::F32(_) => PrimitiveType::F32,
            Self::F64(_) => PrimitiveType::F64,
        }
    }
}

/// A borrowed native scalar column, with exact width and signedness.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PrimitiveSlice<'a> {
    Bool(&'a [bool]),
    I8(&'a [i8]),
    U8(&'a [u8]),
    I16(&'a [i16]),
    U16(&'a [u16]),
    I32(&'a [i32]),
    U32(&'a [u32]),
    I64(&'a [i64]),
    U64(&'a [u64]),
    F32(&'a [f32]),
    F64(&'a [f64]),
}
pub(crate) fn encode_words<T: Copy, const WIDTH: usize>(
    values: &[T],
    bytes: &mut [u8],
    encode: impl Fn(T) -> [u8; WIDTH],
) {
    let (words, tail) = bytes.as_chunks_mut::<WIDTH>();
    debug_assert!(tail.is_empty());
    debug_assert_eq!(words.len(), values.len());
    for (word, &value) in words.iter_mut().zip(values) {
        *word = encode(value);
    }
}

// Dispatch on the column type once per contiguous output range. TTree
// baskets use big-endian words and direct RNTuple pages use little-endian
// words. RNTuple handles its bit-packed booleans separately.
macro_rules! slice_encoder {
    ($name:ident, $to_bytes:ident) => {
        pub(crate) fn $name(self, bytes: &mut [u8]) {
            match self {
                Self::Bool(v) => encode_words(v, bytes, |x| [u8::from(x)]),
                Self::I8(v) => encode_words(v, bytes, i8::$to_bytes),
                Self::U8(v) => bytes.copy_from_slice(v),
                Self::I16(v) => encode_words(v, bytes, i16::$to_bytes),
                Self::U16(v) => encode_words(v, bytes, u16::$to_bytes),
                Self::I32(v) => encode_words(v, bytes, i32::$to_bytes),
                Self::U32(v) => encode_words(v, bytes, u32::$to_bytes),
                Self::I64(v) => encode_words(v, bytes, i64::$to_bytes),
                Self::U64(v) => encode_words(v, bytes, u64::$to_bytes),
                Self::F32(v) => encode_words(v, bytes, f32::$to_bytes),
                Self::F64(v) => encode_words(v, bytes, f64::$to_bytes),
            }
        }
    };
}

impl<'a> PrimitiveSlice<'a> {
    slice_encoder!(write_be, to_be_bytes);
    slice_encoder!(write_le, to_le_bytes);

    pub fn kind(self) -> PrimitiveType {
        match self {
            Self::Bool(_) => PrimitiveType::Bool,
            Self::I8(_) => PrimitiveType::I8,
            Self::U8(_) => PrimitiveType::U8,
            Self::I16(_) => PrimitiveType::I16,
            Self::U16(_) => PrimitiveType::U16,
            Self::I32(_) => PrimitiveType::I32,
            Self::U32(_) => PrimitiveType::U32,
            Self::I64(_) => PrimitiveType::I64,
            Self::U64(_) => PrimitiveType::U64,
            Self::F32(_) => PrimitiveType::F32,
            Self::F64(_) => PrimitiveType::F64,
        }
    }
    pub fn len(self) -> usize {
        match self {
            Self::Bool(values) => values.len(),
            Self::I8(values) => values.len(),
            Self::U8(values) => values.len(),
            Self::I16(values) => values.len(),
            Self::U16(values) => values.len(),
            Self::I32(values) => values.len(),
            Self::U32(values) => values.len(),
            Self::I64(values) => values.len(),
            Self::U64(values) => values.len(),
            Self::F32(values) => values.len(),
            Self::F64(values) => values.len(),
        }
    }
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }
    pub(crate) fn range(self, range: Range<usize>) -> Self {
        match self {
            Self::Bool(values) => Self::Bool(&values[range]),
            Self::I8(values) => Self::I8(&values[range]),
            Self::U8(values) => Self::U8(&values[range]),
            Self::I16(values) => Self::I16(&values[range]),
            Self::U16(values) => Self::U16(&values[range]),
            Self::I32(values) => Self::I32(&values[range]),
            Self::U32(values) => Self::U32(&values[range]),
            Self::I64(values) => Self::I64(&values[range]),
            Self::U64(values) => Self::U64(&values[range]),
            Self::F32(values) => Self::F32(&values[range]),
            Self::F64(values) => Self::F64(&values[range]),
        }
    }
    pub fn get(self, index: usize) -> Option<ScalarValue> {
        match self {
            Self::Bool(values) => values.get(index).copied().map(ScalarValue::Bool),
            Self::I8(values) => values.get(index).copied().map(ScalarValue::I8),
            Self::U8(values) => values.get(index).copied().map(ScalarValue::U8),
            Self::I16(values) => values.get(index).copied().map(ScalarValue::I16),
            Self::U16(values) => values.get(index).copied().map(ScalarValue::U16),
            Self::I32(values) => values.get(index).copied().map(ScalarValue::I32),
            Self::U32(values) => values.get(index).copied().map(ScalarValue::U32),
            Self::I64(values) => values.get(index).copied().map(ScalarValue::I64),
            Self::U64(values) => values.get(index).copied().map(ScalarValue::U64),
            Self::F32(values) => values.get(index).copied().map(ScalarValue::F32),
            Self::F64(values) => values.get(index).copied().map(ScalarValue::F64),
        }
    }
}

/// Borrowed input in the field's exact native type.
#[derive(Clone, Copy)]
pub enum FieldValues<'a> {
    Scalar(PrimitiveSlice<'a>),
    FixedArray {
        dimensions: &'a [usize],
        values: PrimitiveSlice<'a>,
    },
}

impl<'a> From<crate::FixedArrayColumns<'a>> for FieldValues<'a> {
    fn from(value: crate::FixedArrayColumns<'a>) -> Self {
        Self::FixedArray {
            dimensions: value.dimensions(),
            values: value.values(),
        }
    }
}

impl<'a> FieldValues<'a> {
    pub(crate) fn parts(self) -> (&'a [usize], PrimitiveSlice<'a>) {
        match self {
            Self::Scalar(values) => (&[], values),
            Self::FixedArray { dimensions, values } => (dimensions, values),
        }
    }
}

pub(crate) enum PrimitiveColumn {
    Bool(BudgetArray<bool>),
    I8(BudgetArray<i8>),
    U8(BudgetArray<u8>),
    I16(BudgetArray<i16>),
    U16(BudgetArray<u16>),
    I32(BudgetArray<i32>),
    U32(BudgetArray<u32>),
    I64(BudgetArray<i64>),
    U64(BudgetArray<u64>),
    F32(BudgetArray<f32>),
    F64(BudgetArray<f64>),
}
impl PrimitiveColumn {
    pub(crate) fn new(
        budget: &MemoryBudget,
        kind: PrimitiveType,
        len: usize,
    ) -> Result<Self, Error> {
        Ok(match kind {
            PrimitiveType::Bool => Self::Bool(BudgetArray::filled(budget, len, false, 0)?),
            PrimitiveType::I8 => Self::I8(BudgetArray::filled(budget, len, 0, 0)?),
            PrimitiveType::U8 => Self::U8(BudgetArray::filled(budget, len, 0, 0)?),
            PrimitiveType::I16 => Self::I16(BudgetArray::filled(budget, len, 0, 0)?),
            PrimitiveType::U16 => Self::U16(BudgetArray::filled(budget, len, 0, 0)?),
            PrimitiveType::I32 => Self::I32(BudgetArray::filled(budget, len, 0, 0)?),
            PrimitiveType::U32 => Self::U32(BudgetArray::filled(budget, len, 0, 0)?),
            PrimitiveType::I64 => Self::I64(BudgetArray::filled(budget, len, 0, 0)?),
            PrimitiveType::U64 => Self::U64(BudgetArray::filled(budget, len, 0, 0)?),
            PrimitiveType::F32 => Self::F32(BudgetArray::filled(budget, len, 0., 0)?),
            PrimitiveType::F64 => Self::F64(BudgetArray::filled(budget, len, 0., 0)?),
        })
    }
    pub(crate) fn view(&self) -> PrimitiveSlice<'_> {
        self.range(0..self.len())
    }
    fn len(&self) -> usize {
        match self {
            Self::Bool(values) => values.as_slice().len(),
            Self::I8(values) => values.as_slice().len(),
            Self::U8(values) => values.as_slice().len(),
            Self::I16(values) => values.as_slice().len(),
            Self::U16(values) => values.as_slice().len(),
            Self::I32(values) => values.as_slice().len(),
            Self::U32(values) => values.as_slice().len(),
            Self::I64(values) => values.as_slice().len(),
            Self::U64(values) => values.as_slice().len(),
            Self::F32(values) => values.as_slice().len(),
            Self::F64(values) => values.as_slice().len(),
        }
    }
    pub(crate) fn range(&self, range: Range<usize>) -> PrimitiveSlice<'_> {
        match self {
            Self::Bool(values) => PrimitiveSlice::Bool(&values.as_slice()[range]),
            Self::I8(values) => PrimitiveSlice::I8(&values.as_slice()[range]),
            Self::U8(values) => PrimitiveSlice::U8(&values.as_slice()[range]),
            Self::I16(values) => PrimitiveSlice::I16(&values.as_slice()[range]),
            Self::U16(values) => PrimitiveSlice::U16(&values.as_slice()[range]),
            Self::I32(values) => PrimitiveSlice::I32(&values.as_slice()[range]),
            Self::U32(values) => PrimitiveSlice::U32(&values.as_slice()[range]),
            Self::I64(values) => PrimitiveSlice::I64(&values.as_slice()[range]),
            Self::U64(values) => PrimitiveSlice::U64(&values.as_slice()[range]),
            Self::F32(values) => PrimitiveSlice::F32(&values.as_slice()[range]),
            Self::F64(values) => PrimitiveSlice::F64(&values.as_slice()[range]),
        }
    }
    pub(crate) fn set(&mut self, at: usize, value: ScalarValue) {
        match (self, value) {
            (Self::Bool(values), ScalarValue::Bool(value)) => values.as_mut_slice()[at] = value,
            (Self::I8(values), ScalarValue::I8(value)) => values.as_mut_slice()[at] = value,
            (Self::U8(values), ScalarValue::U8(value)) => values.as_mut_slice()[at] = value,
            (Self::I16(values), ScalarValue::I16(value)) => values.as_mut_slice()[at] = value,
            (Self::U16(values), ScalarValue::U16(value)) => values.as_mut_slice()[at] = value,
            (Self::I32(values), ScalarValue::I32(value)) => values.as_mut_slice()[at] = value,
            (Self::U32(values), ScalarValue::U32(value)) => values.as_mut_slice()[at] = value,
            (Self::I64(values), ScalarValue::I64(value)) => values.as_mut_slice()[at] = value,
            (Self::U64(values), ScalarValue::U64(value)) => values.as_mut_slice()[at] = value,
            (Self::F32(values), ScalarValue::F32(value)) => values.as_mut_slice()[at] = value,
            (Self::F64(values), ScalarValue::F64(value)) => values.as_mut_slice()[at] = value,
            _ => unreachable!("validated primitive column type"),
        }
    }
    pub(crate) fn copy_at(&mut self, at: usize, input: PrimitiveSlice<'_>) {
        let range = at..at + input.len();
        match (self, input) {
            (Self::Bool(values), PrimitiveSlice::Bool(input)) => {
                values.as_mut_slice()[range].copy_from_slice(input)
            }
            (Self::I8(values), PrimitiveSlice::I8(input)) => {
                values.as_mut_slice()[range].copy_from_slice(input)
            }
            (Self::U8(values), PrimitiveSlice::U8(input)) => {
                values.as_mut_slice()[range].copy_from_slice(input)
            }
            (Self::I16(values), PrimitiveSlice::I16(input)) => {
                values.as_mut_slice()[range].copy_from_slice(input)
            }
            (Self::U16(values), PrimitiveSlice::U16(input)) => {
                values.as_mut_slice()[range].copy_from_slice(input)
            }
            (Self::I32(values), PrimitiveSlice::I32(input)) => {
                values.as_mut_slice()[range].copy_from_slice(input)
            }
            (Self::U32(values), PrimitiveSlice::U32(input)) => {
                values.as_mut_slice()[range].copy_from_slice(input)
            }
            (Self::I64(values), PrimitiveSlice::I64(input)) => {
                values.as_mut_slice()[range].copy_from_slice(input)
            }
            (Self::U64(values), PrimitiveSlice::U64(input)) => {
                values.as_mut_slice()[range].copy_from_slice(input)
            }
            (Self::F32(values), PrimitiveSlice::F32(input)) => {
                values.as_mut_slice()[range].copy_from_slice(input)
            }
            (Self::F64(values), PrimitiveSlice::F64(input)) => {
                values.as_mut_slice()[range].copy_from_slice(input)
            }
            _ => unreachable!("validated primitive column type"),
        }
    }
}
