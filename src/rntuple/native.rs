use crate::{PrimitiveSlice, PrimitiveType, ScalarValue, primitive::PrimitiveColumn};
use std::ops::Range;

/// The canonical unsplit representation of an exact native scalar.
#[derive(Clone, Copy)]
pub(crate) struct Native {
    pub(crate) primitive: PrimitiveType,
    pub(crate) code: u16,
    pub(crate) bits: u16,
    pub(crate) name: &'static [u8],
}

impl Native {
    pub(crate) const fn of(primitive: PrimitiveType) -> Self {
        use PrimitiveType::*;
        let (code, name): (u16, &[u8]) = match primitive {
            Bool => (0x00, b"bool"),
            I8 => (0x03, b"std::int8_t"),
            U8 => (0x04, b"std::uint8_t"),
            I16 => (0x05, b"std::int16_t"),
            U16 => (0x06, b"std::uint16_t"),
            I32 => (0x07, b"std::int32_t"),
            U32 => (0x08, b"std::uint32_t"),
            I64 => (0x09, b"std::int64_t"),
            U64 => (0x0a, b"std::uint64_t"),
            F32 => (0x0c, b"float"),
            F64 => (0x0d, b"double"),
        };
        let bits = if code == 0 {
            1
        } else {
            (primitive.width() * 8) as u16
        };
        Self {
            primitive,
            code,
            bits,
            name,
        }
    }

    pub(crate) fn from_column(code: u16, name: &[u8]) -> Option<Self> {
        PrimitiveType::ALL
            .into_iter()
            .map(Self::of)
            .find(|native| native.code == code && native.name == name)
    }

    /// Callers bound physical page element counts to signed 32-bit integers.
    pub(crate) fn packed_bytes(self, elements: u64) -> u64 {
        (elements * u64::from(self.bits)).div_ceil(8)
    }

    pub(crate) fn unpack(
        self,
        bytes: &[u8],
        elements: Range<usize>,
        output: &mut PrimitiveColumn,
        start: usize,
    ) {
        if self.primitive == PrimitiveType::Bool {
            for (at, bit) in elements.enumerate() {
                output.set(
                    start + at,
                    ScalarValue::Bool((bytes[bit / 8] >> (bit % 8)) & 1 != 0),
                );
            }
            return;
        }
        let width = self.primitive.width();
        let mut be = [0; 8];
        for (at, chunk) in bytes[elements.start * width..elements.end * width]
            .chunks_exact(width)
            .enumerate()
        {
            let value = &mut be[..width];
            value.copy_from_slice(chunk);
            value.reverse();
            output.set(
                start + at,
                ScalarValue::from_wire(self.primitive, value).expect("native full-width scalar"),
            );
        }
    }

    pub(crate) fn pack(self, bytes: &mut [u8], first: usize, values: PrimitiveSlice<'_>) {
        if let PrimitiveSlice::Bool(values) = values {
            for (bit, &value) in (first..).zip(values) {
                let mask = 1 << (bit % 8);
                let byte = &mut bytes[bit / 8];
                *byte = (*byte & !mask) | (u8::from(value) * mask);
            }
            return;
        }
        let width = self.primitive.width();
        let end = first + values.len();
        for (at, chunk) in bytes[first * width..end * width]
            .chunks_exact_mut(width)
            .enumerate()
        {
            values
                .get(at)
                .expect("validated native input")
                .write_wire(chunk);
            chunk.reverse();
        }
    }
}
