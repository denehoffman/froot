//! Persistent class and member descriptions shared by codecs and StreamerInfo.
use crate::PrimitiveType;

#[derive(PartialEq, Eq)]
/// A persistent ROOT class declaration used to prepare an encoder.
pub struct Class {
    pub(crate) name: &'static [u8],
    pub(crate) version: u32,
    pub(crate) checksum: u32,
    pub(crate) elements: &'static [Element],
}
impl Class {
    /// Declare StreamerInfo for an external, objectwise encoder.
    pub const fn new(
        name: &'static [u8],
        version: u16,
        checksum: u32,
        members: &'static [Element],
    ) -> Self {
        Self {
            name,
            version: version as u32,
            checksum,
            elements: members,
        }
    }
}
#[derive(PartialEq, Eq)]
pub(crate) struct Counter {
    pub version: u32,
    pub name: &'static [u8],
    pub class: &'static [u8],
}
#[derive(PartialEq, Eq)]
/// A base class or persistent member of a ROOT class declaration.
pub struct Element {
    pub(crate) kind: &'static [u8],
    pub(crate) version: u16,
    pub(crate) name: &'static [u8],
    pub(crate) title: &'static [u8],
    pub(crate) type_code: u32,
    pub(crate) size: u32,
    pub(crate) array_len: u32,
    pub(crate) array_dim: u32,
    pub(crate) max_index: [u32; 5],
    pub(crate) type_name: &'static [u8],
    pub(crate) base_version: Option<u32>,
    pub(crate) counter: Option<Counter>,
    pub(crate) stl: Option<(u32, u32)>,
}
impl Element {
    pub(crate) const fn member(
        kind: &'static [u8],
        name: &'static [u8],
        title: &'static [u8],
        type_name: &'static [u8],
        type_code: u32,
        size: u32,
    ) -> Self {
        Self {
            kind,
            version: 2,
            name,
            title,
            type_code,
            size,
            array_len: 0,
            array_dim: 0,
            max_index: [0; 5],
            type_name,
            base_version: None,
            counter: None,
            stl: None,
        }
    }
    pub(crate) const fn internal_string(name: &'static [u8], title: &'static [u8]) -> Self {
        Self::member(b"TStreamerString", name, title, b"TString", 65, 24)
    }
    pub(crate) const fn internal_object_pointer(
        name: &'static [u8],
        title: &'static [u8],
        class: &'static [u8],
    ) -> Self {
        Self::member(b"TStreamerObjectPointer", name, title, class, 64, 8)
    }
    /// Declare an embedded ordinary primitive std::vector.
    pub const fn primitive_vector(
        name: &'static [u8],
        title: &'static [u8],
        kind: PrimitiveType,
    ) -> Self {
        let profile = crate::vector::VectorProfile::for_kind(kind);
        let mut member = Self::member(
            b"TStreamerSTL",
            name,
            title,
            profile.name,
            500,
            if matches!(kind, PrimitiveType::Bool) {
                40
            } else {
                24
            },
        );
        member.version = 3;
        member.stl = Some((1, profile.element_code));
        member
    }

    /// Declare an ordinary scalar data member in the class dictionary.
    pub const fn scalar(
        name: &'static [u8],
        title: &'static [u8],
        primitive: crate::PrimitiveType,
    ) -> Self {
        let (type_name, code, size): (&[u8], _, _) = match primitive {
            crate::PrimitiveType::Bool => (b"bool", 18, 1),
            crate::PrimitiveType::I8 => (b"char", 1, 1),
            crate::PrimitiveType::U8 => (b"unsigned char", 11, 1),
            crate::PrimitiveType::I16 => (b"short", 2, 2),
            crate::PrimitiveType::U16 => (b"unsigned short", 12, 2),
            crate::PrimitiveType::I32 => (b"int", 3, 4),
            crate::PrimitiveType::U32 => (b"unsigned int", 13, 4),
            crate::PrimitiveType::I64 => (b"Long64_t", 16, 8),
            crate::PrimitiveType::U64 => (b"ULong64_t", 17, 8),
            crate::PrimitiveType::F32 => (b"float", 5, 4),
            crate::PrimitiveType::F64 => (b"double", 8, 8),
        };
        Self::member(b"TStreamerBasicType", name, title, type_name, code, size)
    }
    /// Declare an inline C array in row-major order, including singleton axes.
    /// Returns `None` for invalid dimensions or a size outside ROOT's signed
    /// 32-bit byte limit. ROOT stores one to five positive dimensions.
    pub const fn fixed_array(
        name: &'static [u8],
        title: &'static [u8],
        kind: PrimitiveType,
        dimensions: &[u32],
    ) -> Option<Self> {
        let mut member = Self::scalar(name, title, kind);
        if dimensions.is_empty() || dimensions.len() > member.max_index.len() {
            return None;
        }
        let mut index = 0;
        let mut count = 1;
        while index < dimensions.len() {
            let n = dimensions[index];
            if n == 0 || n > i32::MAX as u32 / member.size {
                return None;
            }
            member.max_index[index] = n;
            member.size *= n;
            count *= n;
            index += 1;
        }
        member.type_code += super::numeric::ARRAY_OFFSET;
        member.array_len = count;
        member.array_dim = dimensions.len() as u32;
        Some(member)
    }

    /// Declare a persisted embedded TObject-derived member.
    pub const fn object(
        name: &'static [u8],
        title: &'static [u8],
        class: &'static [u8],
        size: u32,
    ) -> Self {
        Self::member(b"TStreamerObject", name, title, class, 61, size)
    }
    /// Declare a persisted base and its dictionary checksum.
    pub const fn base(
        class: &'static [u8],
        title: &'static [u8],
        version: u16,
        checksum: u32,
        size: u32,
    ) -> Self {
        let mut base = Self::member(b"TStreamerBase", class, title, b"BASE", 0, size);
        base.version = 3;
        base.base_version = Some(version as u32);
        base.max_index[1] = checksum;
        base
    }
    /// Declare ROOT's TObject 1 base.
    pub const fn tobject_base() -> Self {
        let class = crate::physics::OBJECT_V1;
        let mut base = Self::base(
            class.name,
            b"Basic ROOT object",
            class.version,
            class.checksum,
            16,
        );
        base.type_code = 66;
        base
    }
}

pub(crate) const USER_MAP: Class = Class::new(
    b"TMap",
    3,
    4274299784,
    &[
        Element::base(
            b"TCollection",
            b"Collection abstract base class",
            3,
            1474546588,
            48,
        ),
        Element::member(
            b"TStreamerObjectPointer",
            b"fTable",
            b"Hash table used to store TPair's",
            b"THashTable*",
            64,
            8,
        ),
    ],
);

pub(crate) const USER_STRING: Class = Class::new(
    b"TObjString",
    1,
    2626570240,
    &[
        Element::tobject_base(),
        Element::internal_string(b"fString", b"wrapped TString"),
    ],
);

const PARAMETER_NAME: Element = Element::internal_string(b"fName", b"");
const PARAMETER_BASE: Element = Element::tobject_base();
const fn long_parameter(width: u32) -> Class {
    Class::new(
        b"TParameter<long>",
        2,
        2441802020,
        if width == 4 {
            &LONG_PARAMETER_FIELDS_32
        } else {
            &LONG_PARAMETER_FIELDS_64
        },
    )
}
const LONG_PARAMETER_FIELDS_32: [Element; 3] = [
    PARAMETER_BASE,
    PARAMETER_NAME,
    Element::member(b"TStreamerBasicType", b"fVal", b"", b"long", 4, 4),
];
const LONG_PARAMETER_FIELDS_64: [Element; 3] = [
    PARAMETER_BASE,
    PARAMETER_NAME,
    Element::member(b"TStreamerBasicType", b"fVal", b"", b"long", 4, 8),
];
pub(crate) const USER_LONG32: Class = long_parameter(4);
pub(crate) const USER_PARAMETERS: &[(&Class, PrimitiveType)] = &[
    (
        &Class::new(
            b"TParameter<bool>",
            2,
            3329780652,
            &[
                PARAMETER_BASE,
                PARAMETER_NAME,
                Element::scalar(b"fVal", b"", PrimitiveType::Bool),
            ],
        ),
        PrimitiveType::Bool,
    ),
    (
        &Class::new(
            b"TParameter<float>",
            2,
            1396280242,
            &[
                PARAMETER_BASE,
                PARAMETER_NAME,
                Element::scalar(b"fVal", b"", PrimitiveType::F32),
            ],
        ),
        PrimitiveType::F32,
    ),
    (
        &Class::new(
            b"TParameter<double>",
            2,
            1968899544,
            &[
                PARAMETER_BASE,
                PARAMETER_NAME,
                Element::scalar(b"fVal", b"", PrimitiveType::F64),
            ],
        ),
        PrimitiveType::F64,
    ),
    (
        &Class::new(
            b"TParameter<int>",
            2,
            4270151672,
            &[
                PARAMETER_BASE,
                PARAMETER_NAME,
                Element::scalar(b"fVal", b"", PrimitiveType::I32),
            ],
        ),
        PrimitiveType::I32,
    ),
    (&long_parameter(8), PrimitiveType::I64),
    (
        &Class::new(
            b"TParameter<Long64_t>",
            2,
            3647805264,
            &[
                PARAMETER_BASE,
                PARAMETER_NAME,
                Element::scalar(b"fVal", b"", PrimitiveType::I64),
            ],
        ),
        PrimitiveType::I64,
    ),
];
