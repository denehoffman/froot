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
    registry.register_conventional(
        &MEASUREMENTS,
        &[
            ObjectMemberVersion {
                member: b"first",
                version: 3,
            },
            ObjectMemberVersion {
                member: b"last",
                version: 3,
            },
        ],
        policy,
    )?;
    Ok(registry)
}

static MEASUREMENTS: ClassDeclaration = ClassDeclaration::new(
    b"Measurements",
    1,
    3_567_052_566,
    &[
        MemberDeclaration::tobject_base(),
        MemberDeclaration::scalar(b"valid", b"", PrimitiveType::Bool),
        MemberDeclaration::scalar(b"sign", b"", PrimitiveType::I8),
        MemberDeclaration::scalar(b"mask", b"", PrimitiveType::U8),
        MemberDeclaration::scalar(b"charge", b"", PrimitiveType::I16),
        MemberDeclaration::scalar(b"count", b"", PrimitiveType::U16),
        MemberDeclaration::scalar(b"index", b"", PrimitiveType::I32),
        MemberDeclaration::scalar(b"flags", b"", PrimitiveType::U32),
        MemberDeclaration::scalar(b"delta", b"", PrimitiveType::I64),
        MemberDeclaration::scalar(b"event", b"", PrimitiveType::U64),
        MemberDeclaration::scalar(b"weight", b"", PrimitiveType::F32),
        MemberDeclaration::scalar(b"energy", b"", PrimitiveType::F64),
        MemberDeclaration::fixed_array(b"single", b"", PrimitiveType::I16, &[1]).unwrap(),
        MemberDeclaration::fixed_array(b"bins", b"", PrimitiveType::I32, &[2, 3]).unwrap(),
        MemberDeclaration::fixed_array(b"edges", b"", PrimitiveType::F64, &[3]).unwrap(),
        MemberDeclaration::fixed_array(b"cuts", b"", PrimitiveType::Bool, &[3]).unwrap(),
        MemberDeclaration::object(b"first", b"", b"HitPoint", 32),
        MemberDeclaration::object(b"last", b"", b"HitPoint", 32),
    ],
);
