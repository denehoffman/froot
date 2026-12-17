//! Versioned physics dictionaries. A class version identifies a stored schema.
//! Layouts describe the decoding rules that compatible versions may share.
use crate::{
    EncodeTarget, Error, FieldType, MemoryBudget, MetadataClass, ObjectMemberVersion,
    PrimitiveType, RecordField, Schema, SourceClass,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    Object,
    Vector2,
    Vector3,
    Lorentz,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ClassVersion {
    pub name: &'static [u8],
    pub version: u16,
    pub checksum: u32,
    pub layout: Layout,
}

pub(crate) const OBJECT_V1: ClassVersion = ClassVersion {
    name: b"TObject",
    version: 1,
    checksum: 0x901bc02d,
    layout: Layout::Object,
};

pub(crate) const VECTOR2_V3: ClassVersion = ClassVersion {
    name: b"TVector2",
    version: 3,
    checksum: 0x0089b7f4,
    layout: Layout::Vector2,
};

pub(crate) const VECTOR3_V3: ClassVersion = ClassVersion {
    name: b"TVector3",
    version: 3,
    checksum: 0xabb6be1e,
    layout: Layout::Vector3,
};

pub(crate) const LORENTZ_V4: ClassVersion = ClassVersion {
    name: b"TLorentzVector",
    version: 4,
    checksum: 0xe3dec1a1,
    layout: Layout::Lorentz,
};

// Reading one transport never implies support for a different transport or for writing.
pub(crate) const OBJECTWISE: &[ClassVersion] = &[OBJECT_V1, VECTOR2_V3, VECTOR3_V3, LORENTZ_V4];
pub(crate) const MEMBERWISE: &[ClassVersion] = &[VECTOR3_V3, LORENTZ_V4];
pub(crate) const WRITABLE: &[ClassVersion] = &[OBJECT_V1, VECTOR2_V3, VECTOR3_V3, LORENTZ_V4];

// TBranchObject supplies only a class name. Adding an explicit output version
// must not silently change which version an unversioned branch writes.
pub(crate) const BRANCH_DEFAULTS: &[ClassVersion] = &[VECTOR2_V3, VECTOR3_V3, LORENTZ_V4];

pub(crate) fn branch_default(name: &[u8]) -> Option<ClassVersion> {
    BRANCH_DEFAULTS
        .iter()
        .copied()
        .find(|class| class.name == name)
}

// StreamerInfo names an embedded class but omits its version. Bind it through
// the parent layout, exactly as an external ClassDeclaration would.
pub(crate) fn embedded_versions(name: &[u8], version: u16) -> &'static [ObjectMemberVersion] {
    match WRITABLE
        .iter()
        .find(|c| c.name == name && c.version == version)
        .map(|c| c.layout)
    {
        Some(Layout::Lorentz) => &[ObjectMemberVersion {
            member: b"fP",
            version: VECTOR3_V3.version,
        }],
        _ => &[],
    }
}

impl ClassVersion {
    pub(crate) const fn evidence(self) -> MetadataClass<'static> {
        MetadataClass {
            name: self.name,
            version: self.version,
            checksum: Some(self.checksum),
        }
    }

    pub(crate) fn target(self) -> EncodeTarget<'static> {
        EncodeTarget::objectwise(self.name, self.version)
    }

    pub(crate) fn validate(self, source: &SourceClass) -> Result<(), &'static str> {
        if source.name() != self.name || source.version() != self.version {
            return Err("unexpected physics class or version");
        }
        let scalar_names: &[&[u8]] = match self.layout {
            Layout::Object => {
                if source.checksum().is_some_and(|c| c != self.checksum) {
                    return Err("unqualified TObject base checksum");
                }
                return Ok(());
            }
            Layout::Lorentz => &[b"fE"],
            Layout::Vector2 => &[b"fX", b"fY"],
            Layout::Vector3 => &[b"fX", b"fY", b"fZ"],
        };
        if source.checksum() != Some(self.checksum) {
            return Err("physics source checksum is not qualified");
        }
        let mut members = source.members();
        if !members.next().is_some_and(|member| {
            member.name == OBJECT_V1.name
                && member.type_code == 66
                && member.base_version == Some(OBJECT_V1.version)
        }) {
            return Err("physics base declaration");
        }
        if self.layout == Layout::Lorentz
            && !members.next().is_some_and(|member| {
                member.name == b"fP"
                    && member.type_name == VECTOR3_V3.name
                    && member.type_code == 61
            })
        {
            return Err("physics momentum declaration");
        }
        for name in scalar_names {
            if !members.next().is_some_and(|member| {
                member.name == *name
                    && member.matches_type_name(b"double")
                    && member.type_code == 8
                    && member.array_dim == 0
                    && member.array_len == 0
            }) {
                return Err("physics scalar declaration");
            }
        }
        if members.next().is_some() {
            return Err("extra physics source members");
        }
        Ok(())
    }
}

pub(crate) fn known(name: &[u8]) -> bool {
    OBJECTWISE.iter().any(|class| class.name == name)
}

pub(crate) fn object_schema(budget: &MemoryBudget) -> Result<Schema, Error> {
    Schema::record(
        budget,
        OBJECT_V1.name,
        &[b"fUniqueID".as_slice(), b"fBits"].map(|name| RecordField {
            name,
            value: FieldType::Primitive(PrimitiveType::U32),
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extra_registration_cannot_change_a_branch_default_or_supply_a_missing_dictionary() {
        let mut registry = crate::EncoderRegistry::standard();
        let budget = MemoryBudget::new(500_000).unwrap();
        let target = EncodeTarget::objectwise(LORENTZ_V4.name, 0x3fff);
        registry
            .register(
                target.name,
                target.version,
                std::rc::Rc::new(LORENTZ_V4),
                crate::RegistrationPolicy::RejectConflict,
            )
            .unwrap();
        let (encoder, _) = registry.prepare_branch(target.name, &budget).unwrap();
        assert_eq!(encoder.target().version(), LORENTZ_V4.version);
        assert_eq!(
            registry.prepare(target, &budget).err().unwrap().kind,
            crate::ErrorKind::Unsupported
        );
    }

    #[test]
    fn physics_targets_have_one_default_and_an_exact_output_dictionary() {
        for class in BRANCH_DEFAULTS {
            assert!(WRITABLE.contains(class));
            assert_eq!(
                BRANCH_DEFAULTS
                    .iter()
                    .filter(|c| c.name == class.name)
                    .count(),
                1
            );
        }
        for class in WRITABLE {
            assert!(OBJECTWISE.contains(class));
            let declaration =
                crate::writer::metadata::declaration(class.name, class.version).unwrap();
            assert_eq!(declaration.checksum, class.checksum);
        }
        for class in OBJECTWISE {
            assert_eq!(
                OBJECTWISE
                    .iter()
                    .filter(|c| (c.name, c.version) == (class.name, class.version))
                    .count(),
                1
            );
        }
        for class in MEMBERWISE {
            assert!(OBJECTWISE.contains(class));
            assert!(class.layout != Layout::Object);
        }
    }
}
