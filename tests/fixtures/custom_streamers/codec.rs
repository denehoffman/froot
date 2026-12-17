use froot::{
    ClassDeclaration, DecodeContext, DecodeRequest, DecoderFactory, DecoderFraming, DecoderPlan,
    DecoderRegistry, EncodeContext, EncodeRequest, EncoderCapabilities, EncoderFactory,
    EncoderFraming, EncoderPlan, EncoderRegistry, Error, ErrorKind, FieldHandle, FieldType,
    MemberDeclaration, MemoryBudget, ObjectMemberVersion, PreparedDecoder, PreparedEncoder,
    PrimitiveType, RecordBuilder, RecordField, RecordView, RegistrationPolicy, ScalarValue, Schema,
};
use std::{cell::Cell, rc::Rc};

pub const NAME: &[u8] = b"ExternalRecord";
const CHECKSUM: u32 = 564_890_707;
const MEMBERS: &[MemberDeclaration] = &[
    MemberDeclaration::tobject_base(),
    MemberDeclaration::scalar(b"id", b"", PrimitiveType::I32),
    MemberDeclaration::scalar(b"energy", b"", PrimitiveType::F64),
    MemberDeclaration::object(b"momentum", b"", b"TVector3", 40),
];
static V1: ClassDeclaration = ClassDeclaration::new(NAME, 1, CHECKSUM, MEMBERS);
static V2: ClassDeclaration = ClassDeclaration::new(NAME, 2, CHECKSUM, MEMBERS);
const CHILDREN: &[ObjectMemberVersion] = &[ObjectMemberVersion {
    member: b"momentum",
    version: 3,
}];

#[derive(Clone, Default)]
pub struct Codec {
    // Sequential codec plans may share local state without requiring Send.
    pub calls: Rc<Cell<u32>>,
    decode_workspace: usize,
}

impl Codec {
    pub fn with_decode_workspace(mut self, bytes: usize) -> Self {
        self.decode_workspace = bytes;
        self
    }
}

pub fn register_decoder(
    registry: &mut DecoderRegistry,
    version: u16,
    codec: Codec,
    policy: RegistrationPolicy,
) -> Result<(), Error> {
    registry.require_registration(NAME)?;
    registry.register(NAME, version, Rc::new(codec), policy)
}

pub fn register_encoder(
    registry: &mut EncoderRegistry,
    version: u16,
    codec: Codec,
    policy: RegistrationPolicy,
) -> Result<(), Error> {
    let declaration = match version {
        1 => &V1,
        2 => &V2,
        _ => {
            return Err(Error::codec(
                ErrorKind::Unsupported,
                "unsupported external record version",
            ));
        }
    };
    registry.register_declared(declaration, CHILDREN, Rc::new(codec), policy)
}

fn schema(budget: &MemoryBudget, base: &Schema, momentum: &Schema) -> Result<Schema, Error> {
    Schema::record(
        budget,
        NAME,
        &[
            RecordField {
                name: b"TObject",
                value: FieldType::Record(base),
            },
            RecordField {
                name: b"id",
                value: FieldType::Primitive(PrimitiveType::I32),
            },
            RecordField {
                name: b"energy",
                value: FieldType::Primitive(PrimitiveType::F64),
            },
            RecordField {
                name: b"momentum",
                value: FieldType::Record(momentum),
            },
        ],
    )
}

struct Reader {
    version: u16,
    base: PreparedDecoder,
    momentum: PreparedDecoder,
    codec: Codec,
}

impl DecoderFactory for Codec {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<PreparedDecoder, Error> {
        let version = request.source().version();
        let members = [
            (b"TObject".as_slice(), 66),
            (b"id", 3),
            (b"energy", 8),
            (b"momentum", 61),
        ];
        let source = request.source();
        if !matches!(version, 1 | 2)
            || source.checksum() != Some(CHECKSUM)
            || !source
                .members()
                .map(|member| (member.name, member.type_code))
                .eq(members)
        {
            return Err(request.error(
                ErrorKind::Unsupported,
                "external record declaration differs",
            ));
        }
        let base = request.prepare_child(b"TObject", Some(1))?;
        let momentum = request.prepare_child(b"TVector3", Some(3))?;
        let schema = schema(&request.memory_budget(), base.schema(), momentum.schema())?;
        request.finish(
            schema,
            DecoderFraming::Counted,
            Reader {
                version,
                base,
                momentum,
                codec: self.clone(),
            },
        )
    }
}

fn read_id(input: &mut DecodeContext<'_>, output: &mut RecordBuilder<'_>) -> Result<(), Error> {
    let mut workspace = input.workspace(4)?;
    workspace
        .as_mut_slice()
        .copy_from_slice(input.read_bytes(4)?);
    let id = i32::from_be_bytes(
        workspace
            .as_slice()
            .try_into()
            .expect("four-byte workspace"),
    );
    output.set(b"id", ScalarValue::I32(id))
}

fn read_energy(input: &mut DecodeContext<'_>, output: &mut RecordBuilder<'_>) -> Result<(), Error> {
    output.set(b"energy", ScalarValue::F64(input.read_f64()?))
}

impl DecoderPlan for Reader {
    fn decode(
        &self,
        input: &mut DecodeContext<'_>,
        output: &mut RecordBuilder<'_>,
    ) -> Result<(), Error> {
        self.codec.calls.set(self.codec.calls.get() + 1);
        let _workspace = (self.codec.decode_workspace != 0)
            .then(|| input.workspace(self.codec.decode_workspace))
            .transpose()?;
        input.decode_child(&self.base, b"TObject", output)?;
        if self.version == 1 {
            read_id(input, output)?;
            read_energy(input, output)?;
            input.decode_child(&self.momentum, b"momentum", output)?;
        } else {
            input.decode_child(&self.momentum, b"momentum", output)?;
            read_energy(input, output)?;
            read_id(input, output)?;
        }
        Ok(())
    }
}

struct Writer {
    version: u16,
    base: PreparedEncoder,
    momentum: PreparedEncoder,
    base_field: FieldHandle,
    momentum_field: FieldHandle,
    id: FieldHandle,
    energy: FieldHandle,
    codec: Codec,
}

impl EncoderFactory for Codec {
    fn prepare(&self, request: &EncodeRequest<'_>) -> Result<PreparedEncoder, Error> {
        let base = request.prepare_child(b"TObject", 1)?;
        let momentum = request.prepare_child(b"TVector3", 3)?;
        let schema = schema(&request.memory_budget(), base.schema(), momentum.schema())?;
        let field = |name: &[u8]| {
            schema
                .field_named(name)
                .map(|field| field.expect("declared field"))
        };
        let plan = Writer {
            version: request.target().version(),
            base: base.clone(),
            momentum: momentum.clone(),
            base_field: field(b"TObject")?,
            momentum_field: field(b"momentum")?,
            id: field(b"id")?,
            energy: field(b"energy")?,
            codec: self.clone(),
        };
        let capacity = base.encoded_capacity() + momentum.encoded_capacity() + 12;
        request.finish(
            schema,
            EncoderFraming::Counted,
            EncoderCapabilities::OBJECTWISE,
            capacity,
            &[base, momentum],
            plan,
        )
    }
}

impl EncoderPlan for Writer {
    fn encode(&self, input: RecordView<'_>, output: &mut EncodeContext<'_>) -> Result<(), Error> {
        self.codec.calls.set(self.codec.calls.get() + 1);
        let mut workspace = output.workspace(4)?;
        workspace
            .as_mut_slice()
            .copy_from_slice(&input.i32(&self.id)?.to_be_bytes());
        output.encode_child(&self.base, &self.base_field, input)?;
        if self.version == 1 {
            output.write_bytes(workspace.as_slice())?;
            output.write_f64(input.f64(&self.energy)?)?;
            output.encode_child(&self.momentum, &self.momentum_field, input)?;
        } else {
            output.encode_child(&self.momentum, &self.momentum_field, input)?;
            output.write_f64(input.f64(&self.energy)?)?;
            output.write_bytes(workspace.as_slice())?;
        }
        Ok(())
    }
}
