use super::{
    builtin_metadata::CLASSES,
    encode::{Counter as ByteCounter, Encoder},
};
use crate::{PrimitiveType, leaf::LeafClass};
pub(super) mod histogram;
use std::io::{self, Seek, Write};

#[derive(PartialEq, Eq)]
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
    const fn member(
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
    pub(super) const fn internal_string(name: &'static [u8], title: &'static [u8]) -> Self {
        Self::member(b"TStreamerString", name, title, b"TString", 65, 24)
    }
    pub(super) const fn internal_object_pointer(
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
        let mut base = Self::base(b"TObject", b"Basic ROOT object", 1, 0x901bc02d, 16);
        base.type_code = 66;
        base
    }
}

/// Encode declarations using Rust ROOT framing, rather than copying serialized
/// producer bytes. Static declarations contain no offsets, references or data.
#[derive(Clone, Copy)]
pub(crate) enum Profile {
    Scalar(LeafClass),
    Fixed(u16),
    Physics,
    Clones,
    BranchElement,
    LorentzVectorBranch,
    CString,
}
impl Profile {
    pub(crate) fn for_target(name: Option<&[u8]>) -> Self {
        match name {
            None => Self::Scalar(LeafClass::Int),
            Some(b"TClonesArray") => Self::Clones,
            Some(crate::vector::LORENTZ_NAME) => Self::LorentzVectorBranch,
            Some(name)
                if crate::vector::VectorProfile::named(name).is_some()
                    || crate::StringEncoding::named(name).is_some() =>
            {
                Self::BranchElement
            }
            Some(_) => Self::Physics,
        }
    }
    fn tables(self) -> [&'static [Class]; 3] {
        [
            CLASSES,
            if matches!(
                self,
                Self::Scalar(_) | Self::Fixed(_) | Self::BranchElement | Self::CString
            ) {
                &[]
            } else {
                super::physics_metadata::CLASSES
            },
            match self {
                Self::Clones => super::clones_metadata::CLASSES,
                Self::BranchElement | Self::LorentzVectorBranch => super::vector_metadata::CLASSES,
                _ => &[],
            },
        ]
    }
    pub(super) fn classes<'a>(self) -> impl Iterator<Item = &'a Class> + Clone {
        self.tables()
            .into_iter()
            .flatten()
            .filter_map(move |class| -> Option<&'a Class> {
                match self {
                    Self::Scalar(leaf) if class.name == b"TLeafI" => Some(leaf_declaration(leaf)),
                    Self::CString if class.name == b"TLeafI" => Some(&super::strings::CHAR_LEAF),
                    Self::Fixed(_) if class.name == b"TLeafI" => None,
                    _ => Some(class),
                }
            })
            .chain(
                LeafClass::ALL
                    .into_iter()
                    .filter_map(move |leaf| match self {
                        Self::Fixed(mask) if mask & leaf.mask() != 0 => {
                            Some(leaf_declaration(leaf))
                        }
                        _ => None,
                    }),
            )
    }
    pub(super) fn emit<W: Write + Seek>(
        self,
        e: &mut Encoder<'_, W>,
        extra: &[Option<&Class>],
    ) -> io::Result<()> {
        emit_classes(e, self.classes().chain(extra.iter().flatten().copied()))
    }
    pub(super) fn size(self, extra: &[Option<&Class>]) -> io::Result<usize> {
        measure_classes(self.classes().chain(extra.iter().flatten().copied()))
    }
    pub(crate) fn resident_bytes(self) -> u64 {
        let tables = self.tables();
        let mut bytes: usize = tables
            .iter()
            .map(|table| std::mem::size_of_val(*table))
            .sum();
        bytes += self
            .classes()
            .map(|class| class.storage_bytes())
            .sum::<usize>();
        bytes as u64
    }
}

pub(super) fn emit_classes<'a, W: Write + Seek>(
    e: &mut Encoder<'_, W>,
    classes: impl Iterator<Item = &'a Class> + Clone,
) -> io::Result<()> {
    let list = e.begin_frame(5)?;
    e.tobject()?;
    e.string(b"")?;
    e.u32(classes.clone().count() as u32)?;
    for class in classes {
        let (object, _) = e.object(b"TStreamerInfo")?;
        let info = e.begin_frame(10)?;
        e.named(class.name, b"")?;
        e.u32(class.checksum)?;
        e.u32(class.version)?;
        let (elements_object, _) = e.object(b"TObjArray")?;
        let elements = e.array(class.elements.len())?;
        for el in class.elements {
            let (object, _) = e.object(el.kind)?;
            let derived = e.begin_frame(el.version)?;
            let base = e.begin_frame(4)?;
            e.named(el.name, el.title)?;
            e.u32(el.type_code)?;
            e.u32(el.size)?;
            e.u32(el.array_len)?;
            e.u32(el.array_dim)?;
            for index in el.max_index {
                e.u32(index)?;
            }
            e.string(el.type_name)?;
            e.end_frame(base)?;
            if let Some(version) = el.base_version {
                e.u32(version)?;
            }
            if let Some(counter) = &el.counter {
                e.u32(counter.version)?;
                e.string(counter.name)?;
                e.string(counter.class)?;
            }
            if let Some((kind, contained)) = el.stl {
                e.u32(kind)?;
                e.u32(contained)?;
            }
            e.end_frame(derived)?;
            e.end_frame(object)?;
        }
        e.end_frame(elements)?;
        e.end_frame(elements_object)?;
        e.end_frame(info)?;
        e.end_frame(object)?;
        e.u8(0)?; // Empty TList per-element option, distinct from TString.
    }
    e.end_frame(list)
}

pub(super) fn measure_classes<'a>(
    classes: impl Iterator<Item = &'a Class> + Clone,
) -> io::Result<usize> {
    let mut sink = ByteCounter::default();
    let mut e = Encoder {
        sink: &mut sink,
        pos: 0,
        base: 0,
    };
    emit_classes(&mut e, classes)?;
    Ok(e.pos as usize)
}
impl Class {
    pub(crate) fn storage_bytes(&self) -> usize {
        let mut bytes = self.name.len() + std::mem::size_of_val(self.elements);
        for element in self.elements {
            bytes += element.kind.len()
                + element.name.len()
                + element.title.len()
                + element.type_name.len();
            if let Some(counter) = &element.counter {
                bytes += counter.name.len() + counter.class.len();
            }
        }
        bytes
    }
}
/// The wire container is independent of the class encoded in each entry.
pub(super) fn object_branch_classes() -> impl Iterator<Item = &'static Class> {
    super::physics_metadata::CLASSES
        .iter()
        .filter(|class| matches!(class.name, b"TBranchObject" | b"TLeafObject"))
}

pub(crate) fn has_builtin_name(name: &[u8]) -> bool {
    crate::vector::VectorClass::named(name).is_some()
        || crate::StringEncoding::named(name).is_some()
        || name == b"TLeafC"
        || name == USER_MAP.name
        || name == USER_STRING.name
        || USER_PARAMETERS.iter().any(|(class, _)| class.name == name)
        || Profile::Clones
            .classes()
            .chain(&EXTRA_LEAVES)
            .chain(super::vector_metadata::CLASSES)
            .any(|class| class.name == name)
}
pub(crate) fn declaration(name: &[u8], version: u16) -> Option<&'static Class> {
    if name == b"string" && version == crate::strings::VERSION {
        return Some(&super::strings::STD_STRING);
    }
    if name == b"TLeafC" && version == 1 {
        return Some(&super::strings::CHAR_LEAF);
    }
    if let Some(profile) = crate::vector::VectorProfile::named(name) {
        return (version == crate::vector::CLASS_VERSION)
            .then(|| super::vector_metadata::declaration(profile));
    }
    if name == crate::vector::LORENTZ_NAME && version == crate::vector::CLASS_VERSION {
        return Some(&super::vector_metadata::LORENTZ);
    }
    Profile::Clones
        .classes()
        .chain(&EXTRA_LEAVES)
        .chain(super::vector_metadata::CLASSES)
        .find(|class| class.name == name && class.version == version as u32)
}

pub(super) const USER_MAP: Class = Class::new(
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

pub(super) const USER_STRING: Class = Class::new(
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
pub(super) const USER_LONG32: Class = long_parameter(4);
pub(super) const USER_PARAMETERS: &[(&Class, PrimitiveType)] = &[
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
pub(super) fn target_schema(
    budget: &crate::MemoryBudget,
    tree: &[u8],
    field: &[u8],
    primitive: PrimitiveType,
) -> Result<crate::Schema, crate::Error> {
    let evidence = |name: &'static [u8]| {
        let class = CLASSES
            .iter()
            .find(|class| class.name == name)
            .expect("qualified built-in declaration");
        crate::MetadataClass {
            name: class.name,
            version: class.version as u16,
            checksum: Some(class.checksum),
        }
    };
    crate::Schema::build(
        budget,
        tree,
        &[evidence(b"TTree")],
        std::iter::once((
            field,
            Some(crate::Shape::Primitive(primitive)),
            [evidence(b"TBranch"), evidence(b"TLeaf"), {
                let class = leaf_declaration(primitive.leaf().class);
                crate::MetadataClass {
                    name: class.name,
                    version: class.version as u16,
                    checksum: Some(class.checksum),
                }
            }]
            .into_iter(),
        )),
    )
}

fn leaf_declaration(leaf: LeafClass) -> &'static Class {
    let name = leaf.name();
    EXTRA_LEAVES
        .iter()
        .chain(CLASSES)
        .find(|class| class.name == name)
        .expect("qualified ROOT leaf declaration")
}

const fn limits(primitive: PrimitiveType) -> [Element; 3] {
    [
        Element::base(
            b"TLeaf",
            b"Leaf: description of a Branch data type",
            2,
            1830715730,
            112,
        ),
        Element::scalar(
            b"fMinimum",
            b"Minimum value if leaf range is specified",
            primitive,
        ),
        Element::scalar(
            b"fMaximum",
            b"Maximum value if leaf range is specified",
            primitive,
        ),
    ]
}
static EXTRA_LEAVES: [Class; 6] = [
    Class::new(b"TLeafO", 1, 44976339, &limits(PrimitiveType::Bool)),
    Class::new(b"TLeafB", 1, 253643614, &limits(PrimitiveType::I8)),
    Class::new(b"TLeafS", 1, 353169103, &limits(PrimitiveType::I16)),
    Class::new(b"TLeafL", 1, 3727820898, &limits(PrimitiveType::I64)),
    Class::new(b"TLeafF", 1, 987602290, &limits(PrimitiveType::F32)),
    Class::new(b"TLeafD", 1, 294553462, &limits(PrimitiveType::F64)),
];
