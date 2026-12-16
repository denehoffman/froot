use crate::{PrimitiveSlice, PrimitiveType, ScalarValue, primitive::PrimitiveColumn};
use std::ops::Range;

/// Physical page element counts are bounded to signed 32-bit integers.
pub(crate) fn packed_bytes(bits: u16, elements: u64) -> u64 {
    (elements * u64::from(bits)).div_ceil(8)
}

/// Assemble one word from the byte lanes of a complete decoded page.
pub(super) fn split_word(bytes: &[u8], stride: usize, element: usize) -> u64 {
    let mut word = 0u64;
    for (lane, plane) in bytes.chunks_exact(stride).enumerate() {
        word |= u64::from(plane[element]) << (lane * 8);
    }
    word
}

#[derive(Clone, Copy)]
enum Packing {
    Direct,
    Bit,
    Split,
    Zigzag,
}

/// An exact native scalar bound to a physical representation.
#[derive(Clone, Copy)]
pub(crate) struct Native {
    pub(crate) primitive: PrimitiveType,
    pub(crate) code: u16,
    pub(crate) bits: u16,
    pub(crate) name: &'static [u8],
    packing: Packing,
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
            packing: if code == 0 {
                Packing::Bit
            } else {
                Packing::Direct
            },
        }
    }

    pub(crate) fn from_column(code: u16, name: &[u8]) -> Option<Self> {
        use PrimitiveType::*;
        let (primitive, packing) = match code {
            0x11 => (I16, Packing::Zigzag),
            0x12 => (U16, Packing::Split),
            0x13 => (I32, Packing::Zigzag),
            0x14 => (U32, Packing::Split),
            0x15 => (I64, Packing::Zigzag),
            0x16 => (U64, Packing::Split),
            0x18 => (F32, Packing::Split),
            0x19 => (F64, Packing::Split),
            _ => {
                return PrimitiveType::ALL
                    .into_iter()
                    .map(Self::of)
                    .find(|native| native.code == code && native.name == name);
            }
        };
        let native = Self::of(primitive);
        (native.name == name).then_some(Self {
            code,
            packing,
            ..native
        })
    }

    pub(crate) fn unpack(
        self,
        bytes: &[u8],
        elements: Range<usize>,
        output: &mut PrimitiveColumn,
        start: usize,
    ) {
        if matches!(self.packing, Packing::Bit) {
            for (at, bit) in elements.enumerate() {
                output.set(
                    start + at,
                    ScalarValue::Bool((bytes[bit / 8] >> (bit % 8)) & 1 != 0),
                );
            }
            return;
        }
        let width = self.primitive.width();
        if matches!(self.packing, Packing::Split | Packing::Zigzag) {
            // Lanes span the entire decoded page even when this batch uses only a slice.
            let stride = bytes.len() / width;
            for (at, element) in elements.enumerate() {
                let mut word = split_word(bytes, stride, element);
                if matches!(self.packing, Packing::Zigzag) {
                    word = (word >> 1) ^ 0u64.wrapping_sub(word & 1);
                }
                let be = word.to_be_bytes();
                output.set(
                    start + at,
                    ScalarValue::from_wire(self.primitive, &be[8 - width..])
                        .expect("native full-width scalar"),
                );
            }
            return;
        }
        // Dispatch once per page slice. Direct pages store little-endian
        // words, including the exact bit patterns of floating-point values.
        let target = start..start + elements.len();
        let bytes = &bytes[elements.start * width..elements.end * width];
        use PrimitiveColumn::*;
        match output {
            I8(v) => decode_le(bytes, &mut v.as_mut_slice()[target], i8::from_le_bytes),
            U8(v) => v.as_mut_slice()[target].copy_from_slice(bytes),
            I16(v) => decode_le(bytes, &mut v.as_mut_slice()[target], i16::from_le_bytes),
            U16(v) => decode_le(bytes, &mut v.as_mut_slice()[target], u16::from_le_bytes),
            I32(v) => decode_le(bytes, &mut v.as_mut_slice()[target], i32::from_le_bytes),
            U32(v) => decode_le(bytes, &mut v.as_mut_slice()[target], u32::from_le_bytes),
            I64(v) => decode_le(bytes, &mut v.as_mut_slice()[target], i64::from_le_bytes),
            U64(v) => decode_le(bytes, &mut v.as_mut_slice()[target], u64::from_le_bytes),
            F32(v) => decode_le(bytes, &mut v.as_mut_slice()[target], f32::from_le_bytes),
            F64(v) => decode_le(bytes, &mut v.as_mut_slice()[target], f64::from_le_bytes),
            Bool(_) => unreachable!("Boolean pages are bit-packed"),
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

fn decode_le<T, const WIDTH: usize>(
    bytes: &[u8],
    output: &mut [T],
    decode: impl Fn([u8; WIDTH]) -> T,
) {
    let (words, tail) = bytes.as_chunks::<WIDTH>();
    debug_assert!(tail.is_empty());
    debug_assert_eq!(words.len(), output.len());
    for (slot, &word) in output.iter_mut().zip(words) {
        *slot = decode(word);
    }
}
