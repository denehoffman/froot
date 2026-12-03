use froot::{
    ClassDeclaration, EncoderRegistry, Error, MemberDeclaration, ObjectMemberVersion,
    PrimitiveType, RegistrationPolicy,
};

static RUN_BASE: ClassDeclaration = ClassDeclaration::new(
    b"RunBase",
    2,
    109_520_510,
    &[
        MemberDeclaration::tobject_base(),
        MemberDeclaration::scalar(b"run", b"", PrimitiveType::I32),
    ],
);
static POINT: ClassDeclaration = ClassDeclaration::new(
    b"HitPoint",
    3,
    1_428_181_341,
    &[
        MemberDeclaration::tobject_base(),
        MemberDeclaration::scalar(b"channel", b"", PrimitiveType::U32),
        MemberDeclaration::scalar(b"x", b"", PrimitiveType::F64),
    ],
);
static EVENT: ClassDeclaration = ClassDeclaration::new(
    b"RunEvent",
    1,
    1_851_559_961,
    &[
        MemberDeclaration::base(b"RunBase", b"", 2, 109_520_510, 24),
        MemberDeclaration::scalar(b"ordinal", b"", PrimitiveType::I32),
        MemberDeclaration::scalar(b"energy", b"", PrimitiveType::F64),
        MemberDeclaration::object(b"point", b"", b"HitPoint", 32),
    ],
);

pub fn encoders() -> Result<EncoderRegistry, Error> {
    let mut registry = EncoderRegistry::standard();
    let policy = RegistrationPolicy::RejectConflict;
    registry.register_conventional(&RUN_BASE, &[], policy)?;
    registry.register_conventional(&POINT, &[], policy)?;
    registry.register_conventional(
        &EVENT,
        &[ObjectMemberVersion {
            member: b"point",
            version: 3,
        }],
        policy,
    )?;
    Ok(registry)
}
