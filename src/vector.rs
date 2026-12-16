use crate::{MetadataClass, PrimitiveType};

pub(crate) const CLASS_VERSION: u16 = 6;
pub(crate) const STREAMER_FRAME: u16 = 10;
pub(crate) const GEANT4_VERSION: u16 = 4;
pub(crate) const VALUES: &[u8] = b"values";
pub(crate) const LORENTZ_NAME: &[u8] = b"vector<TLorentzVector>";
pub(crate) const LORENTZ_CHECKSUM: u32 = 1_974_203_876;

#[derive(Clone, Copy)]
pub(crate) enum VectorClass {
    // Keep the selector compact. This enum is also part of SourceClass,
    // including source classes attached to unrelated scalar columns.
    Primitive(PrimitiveType),
    Geant4(PrimitiveType),
    Lorentz,
}

impl VectorClass {
    pub fn named(name: &[u8]) -> Option<Self> {
        if name == LORENTZ_NAME {
            Some(Self::Lorentz)
        } else {
            VectorProfile::named(name).map(|profile| Self::Primitive(profile.kind))
        }
    }

    pub fn evidence(self) -> MetadataClass<'static> {
        match self {
            Self::Primitive(kind) => VectorProfile::for_kind(kind).evidence(),
            // Geant4 emits the same checksum for every vector. The STL
            // element type in the file dictionary must also match.
            Self::Geant4(kind) => MetadataClass {
                name: VectorProfile::for_kind(kind).name,
                version: GEANT4_VERSION,
                checksum: Some(0x30000),
            },
            Self::Lorentz => MetadataClass {
                name: LORENTZ_NAME,
                version: CLASS_VERSION,
                checksum: Some(LORENTZ_CHECKSUM),
            },
        }
    }

    pub fn streamer_frame(self) -> u16 {
        match self {
            Self::Geant4(_) => GEANT4_VERSION,
            _ => STREAMER_FRAME,
        }
    }

    pub fn primitive(self) -> Option<PrimitiveType> {
        match self {
            Self::Primitive(kind) | Self::Geant4(kind) => Some(kind),
            Self::Lorentz => None,
        }
    }

    pub fn qualified_member(self, name: &[u8], type_code: u32, stl: Option<(u32, u32)>) -> bool {
        match self {
            Self::Primitive(kind) | Self::Geant4(kind) => {
                VectorProfile::for_kind(kind).qualified_member(name, type_code, stl)
            }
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

pub(crate) fn write_frame_header(header: &mut [u8], body: usize) {
    header[..4].copy_from_slice(&((body as u32 + 2) | 0x4000_0000).to_be_bytes());
    header[4..6].copy_from_slice(&STREAMER_FRAME.to_be_bytes());
}

impl VectorProfile {
    pub(crate) fn body_bytes(self, maximum: usize) -> Result<usize, crate::Error> {
        maximum
            .checked_mul(self.kind.width())
            .and_then(|bytes| bytes.checked_add(4))
            .filter(|&bytes| bytes < 0x4000_0000 - 6)
            .ok_or_else(|| {
                crate::Error::codec(
                    crate::ErrorKind::InvalidRequest,
                    "primitive vector capacity exceeds ROOT framing",
                )
            })
    }

    // A counterless sequence still needs evidence of the element class.
    // Normalize older input dictionaries to the current ROOT vector on write.
    pub(crate) fn skim(field: &crate::FieldHandle) -> Option<Self> {
        if field.shape() != Some(crate::Shape::Sequence) || field.inner_dimensions() != Some(&[]) {
            return None;
        }
        let profile = Self::for_kind(field.sequence_primitive()?);
        field
            .metadata_classes()
            .any(|class| {
                class == profile.evidence()
                    || profile
                        .geant4()
                        .is_some_and(|legacy| class == legacy.evidence())
            })
            .then_some(profile)
    }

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

    pub fn geant4(self) -> Option<VectorClass> {
        (!matches!(self.kind, PrimitiveType::I64 | PrimitiveType::U64))
            .then_some(VectorClass::Geant4(self.kind))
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
