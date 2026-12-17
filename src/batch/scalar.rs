//! Each supported scalar has the same type in a row and a borrowed column.
use super::{Column, EventRow, column_type};
use crate::{Error, FieldHandle, PrimitiveSlice, PrimitiveType};

mod sealed {
    pub trait Sealed: Sized {
        fn extract(value: crate::ScalarValue) -> Option<Self>;
    }
}

/// A native scalar read with its exact stored type. Implemented for Boolean,
/// fixed-width integers, and 32- and 64-bit floating-point numbers.
pub trait Scalar: sealed::Sealed + Copy {
    /// The stored type required by this Rust type.
    const TYPE: PrimitiveType;

    #[doc(hidden)]
    fn column(column: Column<'_>) -> Result<&[Self], Error>;
}

macro_rules! scalars {
    ($($ty:ident => $kind:ident, $method:ident);+ $(;)?) => {$(
        impl<'a> Column<'a> {
            #[doc = concat!("Borrow a slice of `", stringify!($ty), "` values. A different stored type returns an error.")]
            #[inline]
            pub fn $method(&self) -> Result<&'a [$ty], Error> {
                match self.as_primitive()? {
                    PrimitiveSlice::$kind(values) => Ok(values),
                    _ => Err(column_type()),
                }
            }
        }
        impl EventRow<'_> {
            #[doc = concat!("Read an exact `", stringify!($ty), "` from this row.")]
            pub fn $ty(&self, field: &FieldHandle) -> Result<$ty, Error> {
                Ok(self.batch.column(field)?.$method()?[self.index])
            }
        }
        impl sealed::Sealed for $ty {
            #[inline]
            fn extract(value: crate::ScalarValue) -> Option<Self> {
                match value {
                    crate::ScalarValue::$kind(v) => Some(v),
                    _ => None,
                }
            }
        }
        impl Scalar for $ty {
            const TYPE: PrimitiveType = PrimitiveType::$kind;

            #[inline]
            fn column(column: Column<'_>) -> Result<&[Self], Error> {
                column.$method()
            }
        }
    )+};
}

scalars! {
    bool => Bool, as_bool;
    i8 => I8, as_i8;
    u8 => U8, as_u8;
    i16 => I16, as_i16;
    u16 => U16, as_u16;
    i32 => I32, as_i32;
    u32 => U32, as_u32;
    i64 => I64, as_i64;
    u64 => U64, as_u64;
    f32 => F32, as_f32;
    f64 => F64, as_f64;
}
