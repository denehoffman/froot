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
}
impl LeafClass {
    pub(crate) const ALL: [Self; 7] = [
        Self::Int,
        Self::Float,
        Self::Bool,
        Self::Byte,
        Self::Short,
        Self::Long64,
        Self::Double,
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
            Self::Float => b"TLeafF",
            Self::Double => b"TLeafD",
        }
    }

    pub(crate) const fn mask(self) -> u16 {
        1 << self as u8
    }

    pub(crate) const fn width(self) -> usize {
        match self {
            Self::Bool | Self::Byte => 1,
            Self::Short => 2,
            Self::Int | Self::Float => 4,
            Self::Long64 | Self::Double => 8,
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
            (Self::Long64, false) => I64,
            (Self::Long64, true) => U64,
            (Self::Float, false) => F32,
            (Self::Double, false) => F64,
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
