//! ROOT's ordinary single-leaf scalar encodings.
use crate::PrimitiveType;

#[derive(Clone, Copy)]
pub(crate) enum LeafClass {
    Int,
    Float,
    Bool,
    Byte,
    Short,
    Long64,
    Double,
    Long,
    Float16,
    Double32,
    Float16V1,
    Double32V1,
}
impl LeafClass {
    pub(crate) const ALL: [Self; 12] = [
        Self::Int,
        Self::Float,
        Self::Bool,
        Self::Byte,
        Self::Short,
        Self::Long64,
        Self::Double,
        Self::Long,
        Self::Float16,
        Self::Double32,
        Self::Float16V1,
        Self::Double32V1,
    ];

    pub(crate) fn from_name(name: &[u8]) -> Option<Self> {
        Self::ALL.into_iter().find(|class| class.name() == name)
    }

    pub(crate) const fn name(self) -> &'static [u8] {
        match self {
            Self::Bool => b"TLeafO",
            Self::Byte => b"TLeafB",
            Self::Short => b"TLeafS",
            Self::Int => b"TLeafI",
            Self::Long64 => b"TLeafL",
            Self::Long => b"TLeafG",
            Self::Float16 | Self::Float16V1 => b"TLeafF16",
            Self::Double32 | Self::Double32V1 => b"TLeafD32",
            Self::Float => b"TLeafF",
            Self::Double => b"TLeafD",
        }
    }

    pub(crate) fn version(self) -> u16 {
        match self {
            Self::Float16 | Self::Double32 => 2,
            _ => 1,
        }
    }
    pub(crate) fn with_version(self, version: u16) -> Option<Self> {
        match (self, version) {
            (Self::Float16, 1) => Some(Self::Float16V1),
            (Self::Double32, 1) => Some(Self::Double32V1),
            _ if version == self.version() => Some(self),
            _ => None,
        }
    }
    pub(crate) const fn encoding(self) -> Encoding {
        match self {
            Self::Float16 | Self::Float16V1 => Encoding::Float16,
            Self::Double32 | Self::Double32V1 => Encoding::Double32,
            _ => Encoding::Native,
        }
    }
    pub(crate) const fn mask(self) -> u16 {
        1 << self as u8
    }

    pub(crate) const fn width(self) -> usize {
        match self {
            Self::Bool | Self::Byte => 1,
            Self::Short => 2,
            Self::Int | Self::Float | Self::Float16 | Self::Float16V1 => 4,
            Self::Long64 | Self::Long | Self::Double | Self::Double32 | Self::Double32V1 => 8,
        }
    }

    pub(crate) const fn primitive(self, unsigned: bool) -> Option<PrimitiveType> {
        use PrimitiveType::*;
        Some(match (self, unsigned) {
            (Self::Bool, false) => Bool,
            (Self::Byte, false) => I8,
            (Self::Byte, true) => U8,
            (Self::Short, false) => I16,
            (Self::Short, true) => U16,
            (Self::Int, false) => I32,
            (Self::Int, true) => U32,
            (Self::Long64 | Self::Long, false) => I64,
            (Self::Long64 | Self::Long, true) => U64,
            (Self::Float | Self::Float16 | Self::Float16V1, false) => F32,
            (Self::Double | Self::Double32 | Self::Double32V1, false) => F64,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct LeafTarget {
    pub class: LeafClass,
    pub unsigned: bool,
    pub code: u8,
}
impl PrimitiveType {
    pub(crate) const fn leaf(self) -> LeafTarget {
        let (class, unsigned, code) = match self {
            Self::Bool => (LeafClass::Bool, false, b'O'),
            Self::I8 => (LeafClass::Byte, false, b'B'),
            Self::U8 => (LeafClass::Byte, true, b'b'),
            Self::I16 => (LeafClass::Short, false, b'S'),
            Self::U16 => (LeafClass::Short, true, b's'),
            Self::I32 => (LeafClass::Int, false, b'I'),
            Self::U32 => (LeafClass::Int, true, b'i'),
            Self::I64 => (LeafClass::Long64, false, b'L'),
            Self::U64 => (LeafClass::Long64, true, b'l'),
            Self::F32 => (LeafClass::Float, false, b'F'),
            Self::F64 => (LeafClass::Double, false, b'D'),
        };
        LeafTarget {
            class,
            unsigned,
            code,
        }
    }
}

/// The default compact floating-point encodings have a different on-disk
/// stride from the values returned in batches.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Encoding {
    Native,
    Float16,
    Double32,
}

impl Encoding {
    pub(crate) fn width(self, native: usize) -> usize {
        match self {
            Self::Native => native,
            Self::Float16 => 3,
            Self::Double32 => 4,
        }
    }
    pub(crate) fn decode(
        self,
        kind: PrimitiveType,
        bytes: &[u8],
    ) -> Result<crate::ScalarValue, crate::Error> {
        use crate::ScalarValue;
        match self {
            Self::Native => ScalarValue::from_wire(kind, bytes),
            Self::Float16 => Ok(ScalarValue::F32(float16(
                bytes.try_into().expect("Float16_t width"),
            ))),
            Self::Double32 => Ok(ScalarValue::F64(f64::from(f32::from_be_bytes(
                bytes.try_into().expect("Double32_t width"),
            )))),
        }
    }
}

// Float16_t stores the float exponent separately from a 12-bit mantissa,
// its rounding bit and sign. This is not an IEEE binary16 word.
pub(crate) fn float16([exponent, hi, lo]: [u8; 3]) -> f32 {
    let mantissa = u32::from(u16::from_be_bytes([hi, lo]));
    let magnitude = (u32::from(exponent) << 23) | ((mantissa & 0x1fff) << 11);
    f32::from_bits(magnitude | ((mantissa & 0x2000) << 18))
}
