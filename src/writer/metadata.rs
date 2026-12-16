use super::{
    builtin_metadata::CLASSES,
    encode::{Counter as ByteCounter, Encoder},
};
use crate::{PrimitiveType, leaf::LeafClass};
use std::io::{self, Seek, Write};

pub(super) use crate::objects::declaration::Counter;
pub use crate::objects::declaration::{Class, Element};
use crate::objects::declaration::{USER_MAP, USER_PARAMETERS, USER_STRING};
/// Encode declarations using Rust ROOT framing, rather than copying serialized
/// producer bytes. Static declarations contain no offsets, references or data.
#[derive(Clone, Copy)]
pub(crate) enum Profile {
    Scalar(LeafClass),
    Fixed(u16),
    Physics,
    Vector2,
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
            Some(name) if name == crate::physics::VECTOR2_V3.name => Self::Vector2,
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
                Self::Vector2 => std::slice::from_ref(crate::objects::native::dictionary(
                    crate::physics::VECTOR2_V3.name,
                )),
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

// Without a TTree, older readers should not have to resolve modern
// TBranch, TLeaf or ROOT::TIOFeatures declarations just to open a file.
pub(super) fn object_classes() -> impl Iterator<Item = &'static Class> + Clone {
    CLASSES.iter().filter(|class| {
        matches!(
            class.name,
            b"TNamed"
                | b"TObject"
                | b"TList"
                | b"TSeqCollection"
                | b"TCollection"
                | b"TAttLine"
                | b"TAttFill"
                | b"TAttMarker"
                | b"TString"
                | b"TObjArray"
        )
    })
}

pub(super) fn emit_classes<'a, W: Write + Seek>(
    e: &mut Encoder<'_, W>,
    classes: impl Iterator<Item = &'a Class> + Clone,
) -> io::Result<()> {
    // The plot compatibility profile also covers the enclosing
    // StreamerInfo list. Preserve existing output for other profiles.
    let bits = if classes
        .clone()
        .any(|class| matches!(class.name, b"TH1" | b"TGraph"))
    {
        crate::wire::K_NOT_DELETED
    } else {
        0
    };
    let list = e.begin_frame(5)?;
    e.tobject(0, bits)?;
    e.string(b"")?;
    e.u32(classes.clone().count() as u32)?;
    for class in classes {
        let (object, _) = e.object(b"TStreamerInfo")?;
        let info = e.begin_frame(10)?;
        e.named_with_status(class.name, b"", 0, bits)?;
        e.u32(class.checksum)?;
        e.u32(class.version)?;
        let (elements_object, _) = e.object(b"TObjArray")?;
        let elements = e.array_with_bits(class.elements.len(), bits)?;
        for el in class.elements {
            let (object, _) = e.object(el.kind)?;
            let derived = e.begin_frame(el.version)?;
            let base = e.begin_frame(4)?;
            e.named_with_status(el.name, el.title, 0, bits)?;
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
    crate::physics::known(name)
        || crate::vector::VectorClass::named(name).is_some()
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
    if name == crate::physics::VECTOR2_V3.name && version == crate::physics::VECTOR2_V3.version {
        return Some(crate::objects::native::dictionary(name));
    }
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
