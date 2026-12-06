use crate::{MetadataClass, PrimitiveType};

pub(crate) const CLASS_VERSION: u16 = 6;
pub(crate) const STREAMER_FRAME: u16 = 10;
pub(crate) const VALUES: &[u8] = b"values";
pub(crate) const LORENTZ_NAME: &[u8] = b"vector<TLorentzVector>";
pub(crate) const LORENTZ_CHECKSUM: u32 = 1_974_203_876;

#[derive(Clone, Copy)]
pub(crate) enum VectorClass {
    Primitive(VectorProfile),
    Lorentz,
}

impl VectorClass {
    pub fn named(name: &[u8]) -> Option<Self> {
        if name == LORENTZ_NAME {
            Some(Self::Lorentz)
        } else {
            VectorProfile::named(name).map(Self::Primitive)
        }
    }

    pub fn evidence(self) -> MetadataClass<'static> {
        match self {
            Self::Primitive(profile) => profile.evidence(),
            Self::Lorentz => MetadataClass {
                name: LORENTZ_NAME,
                version: CLASS_VERSION,
                checksum: Some(LORENTZ_CHECKSUM),
            },
        }
    }

    pub fn primitive(self) -> Option<PrimitiveType> {
        match self {
            Self::Primitive(profile) => Some(profile.kind),
            Self::Lorentz => None,
        }
    }

    pub fn qualified_member(self, name: &[u8], type_code: u32, stl: Option<(u32, u32)>) -> bool {
        match self {
            Self::Primitive(profile) => profile.qualified_member(name, type_code, stl),
            Self::Lorentz => {
                name == LORENTZ_NAME && matches!(type_code, 300 | 500) && stl == Some((1, 61))
            }
        }
    }
}

/// Exact primitive collection dictionaries in the pinned ROOT profile.
#[derive(Clone, Copy)]
pub(crate) struct VectorProfile {
    pub name: &'static [u8],
    pub kind: PrimitiveType,
    pub checksum: u32,
    pub element_code: u32,
}

impl VectorProfile {
    pub const ALL: [Self; 11] = [
        Self::new(b"vector<bool>", PrimitiveType::Bool, 29929751, 18),
        Self::new(b"vector<char>", PrimitiveType::I8, 29929535, 1),
        Self::new(b"vector<unsigned char>", PrimitiveType::U8, 728903898, 11),
        Self::new(b"vector<short>", PrimitiveType::I16, 89793095, 2),
        Self::new(
            b"vector<unsigned short>",
            PrimitiveType::U16,
            2186716184,
            12,
        ),
        Self::new(b"vector<int>", PrimitiveType::I32, 9976712, 3),
        Self::new(b"vector<unsigned int>", PrimitiveType::U32, 3106279697, 13),
        Self::new(b"vector<Long64_t>", PrimitiveType::I64, 2424165566, 16),
        Self::new(b"vector<ULong64_t>", PrimitiveType::U64, 2977495147, 17),
        Self::new(b"vector<float>", PrimitiveType::F32, 89790107, 5),
        Self::new(b"vector<double>", PrimitiveType::F64, 269370212, 8),
    ];

    const fn new(
        name: &'static [u8],
        kind: PrimitiveType,
        checksum: u32,
        element_code: u32,
    ) -> Self {
        Self {
            name,
            kind,
            checksum,
            element_code,
        }
    }

    pub fn named(name: &[u8]) -> Option<Self> {
        Self::ALL.into_iter().find(|profile| profile.name == name)
    }

    pub const fn for_kind(kind: PrimitiveType) -> Self {
        Self::ALL[kind as usize]
    }

    pub fn evidence(self) -> MetadataClass<'static> {
        MetadataClass {
            name: self.name,
            version: CLASS_VERSION,
            checksum: Some(self.checksum),
        }
    }

    pub fn qualified_member(self, name: &[u8], type_code: u32, stl: Option<(u32, u32)>) -> bool {
        // ROOT stores kStreamer for embedded STL elements and presents kSTL
        // after reading the dictionary. Both codes carry the same STL tag.
        name == self.name && matches!(type_code, 300 | 500) && stl == Some((1, self.element_code))
    }
}
