//! Bind named keys and UserInfo targets to the same checked object encoder.
use super::declaration as metadata;
use super::{graph, histogram};
use crate::wire::{Counter, Encoder};
use crate::{
    BudgetBuffer, EncodeTarget, EncodeTransport, EncoderRegistry, Error, ErrorKind, LoadedObject,
    MemoryBudget, PreparedEncoder, RecordView, ScalarValue,
};
use std::io::{self, Seek, Write};

// Never inherit lifetime flags from the source object.
pub(crate) const LIFETIME_BITS: u32 = (1 << 24) | crate::wire::K_NOT_DELETED;

/// Persisted TObject properties for a named object, list or UserInfo entry.
#[derive(Clone, Copy, Default)]
pub struct UserInfoProperties {
    pub unique_id: u32,
    pub status_bits: u32,
}

pub(crate) struct Target<'a> {
    pub(crate) input: ObjectInput<'a>,
    pub(crate) properties: UserInfoProperties,
}

pub(crate) enum ObjectInput<'a> {
    Named(&'a [u8], &'a [u8]),
    String(&'a [u8]),
    Parameter(EncodeTarget<'a>, &'a [u8], ScalarValue),
    Record(EncodeTarget<'a>, RecordView<'a>),
}

pub(crate) struct BoundObject<'a> {
    pub(crate) class: &'static [u8],
    body: ObjectBody<'a>,
}

enum ObjectBody<'a> {
    Native(&'a dyn super::native::Payload),
    Graph(graph::View<'a>),
    Profile(histogram::profile::View<'a>),
    Histogram(histogram::View<'a>),
    Standard {
        declaration: &'static metadata::Class,
        properties: UserInfoProperties,
        strings: [Option<&'a [u8]>; 2],
        value: Option<ScalarValue>,
    },
    Record {
        encoder: PreparedEncoder,
        bytes: BudgetBuffer,
        used: usize,
    },
}

impl<'a> Target<'a> {
    pub(crate) fn bind(
        &self,
        budget: &MemoryBudget,
        registry: &EncoderRegistry,
    ) -> Result<BoundObject<'a>, Error> {
        let standard = |class: &'static metadata::Class, strings, value| {
            Ok(BoundObject {
                class: class.name,
                body: ObjectBody::Standard {
                    declaration: class,
                    properties: self.properties,
                    strings,
                    value,
                },
            })
        };
        validate_properties(self.properties)?;
        match self.input {
            ObjectInput::Named(name, title) => {
                validate_string(name, true)?;
                validate_string(title, false)?;
                standard(
                    crate::writer::metadata::declaration(b"TNamed", 1).expect("standard TNamed"),
                    [Some(name), Some(title)],
                    None,
                )
            }
            ObjectInput::String(value) => {
                validate_string(value, false)?;
                standard(&metadata::USER_STRING, [Some(value), None], None)
            }
            ObjectInput::Parameter(target, name, value) => {
                validate_string(name, true)?;
                let (class, kind) = metadata::USER_PARAMETERS
                    .iter()
                    .copied()
                    .find(|(class, _)| {
                        class.name == target.name
                            && class.version == u32::from(target.version)
                            && target.transport == EncodeTransport::Objectwise
                    })
                    .ok_or_else(|| {
                        Error::codec(
                            ErrorKind::Unsupported,
                            "unqualified UserInfo parameter target",
                        )
                    })?;
                if kind != value.kind() {
                    return Err(Error::codec(
                        ErrorKind::InvalidRequest,
                        "UserInfo parameter value differs from its target type",
                    ));
                }
                standard(class, [Some(name), None], Some(value))
            }
            ObjectInput::Record(target, input) => {
                BoundObject::bind_record(budget, registry, target, input, true)
            }
        }
    }
}

impl<'a> BoundObject<'a> {
    pub(super) fn native(class: &'static [u8], value: &'a dyn super::native::Payload) -> Self {
        Self {
            class,
            body: ObjectBody::Native(value),
        }
    }

    pub(super) fn bind_profile(profile: histogram::profile::View<'a>) -> Self {
        Self {
            class: profile.class.name,
            body: ObjectBody::Profile(profile),
        }
    }

    pub(super) fn bind_graph(graph: graph::View<'a>) -> Self {
        Self {
            class: graph.class.name,
            body: ObjectBody::Graph(graph),
        }
    }

    pub(super) fn bind_histogram(histogram: histogram::View<'a>) -> Self {
        Self {
            class: histogram.class.name,
            body: ObjectBody::Histogram(histogram),
        }
    }

    pub(crate) fn from_loaded(
        budget: &MemoryBudget,
        registry: &EncoderRegistry,
        input: &'a LoadedObject,
        user_info: bool,
    ) -> Result<Self, Error> {
        let source = input.source_class();
        let target = EncodeTarget::objectwise(source.name(), source.version());
        let record = input.record();
        let long32 = source.name() == b"TParameter<long>"
            && source
                .members()
                .any(|member| member.name == b"fVal" && member.size == 4);
        let standard = match source.name() {
            b"TNamed" if source.version() == 1 => Some(ObjectInput::Named(
                record.bytes(&copy_field(record, b"fName")?)?,
                record.bytes(&copy_field(record, b"fTitle")?)?,
            )),
            b"TObjString" if source.version() == 1 => Some(ObjectInput::String(
                record.bytes(&copy_field(record, b"fString")?)?,
            )),
            class
                if source.version() == 2
                    && metadata::USER_PARAMETERS
                        .iter()
                        .any(|(entry, _)| entry.name == class) =>
            {
                let value = record.scalar(&copy_field(record, b"fVal")?)?;
                let value = match (long32, value) {
                    (true, ScalarValue::I32(value)) => ScalarValue::I64(i64::from(value)),
                    (_, value) => value,
                };
                Some(ObjectInput::Parameter(
                    target,
                    record.bytes(&copy_field(record, b"fName")?)?,
                    value,
                ))
            }
            _ => None,
        };
        let mut bound = if let Some(input) = standard {
            let base = record.record(&copy_field(record, b"TObject")?)?;
            let properties = UserInfoProperties {
                unique_id: base.u32(&copy_field(base, b"fUniqueID")?)?,
                status_bits: base.u32(&copy_field(base, b"fBits")?)? & !LIFETIME_BITS,
            };
            Target { input, properties }.bind(budget, registry)?
        } else {
            Self::bind_record(budget, registry, target, record, user_info)?
        };
        let declaration = match &mut bound.body {
            ObjectBody::Standard { declaration, .. } => {
                if long32 {
                    *declaration = &metadata::USER_LONG32;
                }
                *declaration
            }
            ObjectBody::Record { encoder, .. } => encoder.target().declaration(),
            _ => unreachable!("loaded records use the standard or registered encoder"),
        };
        if source
            .checksum()
            .is_some_and(|checksum| checksum != declaration.checksum)
        {
            return Err(Error::codec(
                ErrorKind::Unsupported,
                "source and output class checksums differ",
            ));
        }
        Ok(bound)
    }

    pub(crate) fn bind_record(
        budget: &MemoryBudget,
        registry: &EncoderRegistry,
        target: EncodeTarget<'_>,
        input: RecordView<'_>,
        user_info: bool,
    ) -> Result<Self, Error> {
        let encoder = registry.prepare(target, budget)?;
        if user_info && !encoder.counted_tobject() {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "UserInfo requires a counted TObject-derived encoder",
            ));
        }
        if !input.compatible(encoder.schema()) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "incompatible object schema for output encoder",
            ));
        }
        encoder.preflight(input)?;
        let capacity = encoder
            .record_string_size(input)
            .unwrap_or_else(|| encoder.encoded_capacity());
        let mut bytes = budget.allocate_buffer(capacity)?;
        let used = encoder.run(input, bytes.as_mut_slice())?;
        Ok(Self {
            class: encoder.target().name(),
            body: ObjectBody::Record {
                encoder,
                bytes,
                used,
            },
        })
    }

    pub(crate) fn size(&self) -> io::Result<usize> {
        let mut counter = Counter::default();
        let mut encoder = Encoder {
            sink: &mut counter,
            pos: 0,
            base: 0,
        };
        self.emit(&mut encoder)?;
        Ok(encoder.pos as usize)
    }

    pub(crate) fn emit<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        match &self.body {
            ObjectBody::Native(value) => super::native::emit(*value, e),
            ObjectBody::Profile(profile) => profile.emit(e),
            ObjectBody::Graph(graph) => graph.emit(e),
            ObjectBody::Histogram(histogram) => histogram.emit(e),
            ObjectBody::Standard {
                declaration,
                properties,
                strings,
                value,
            } => {
                let body = e.begin_frame(declaration.version as u16)?;
                tobject(e, *properties)?;
                for bytes in strings.iter().flatten() {
                    e.string(bytes)?;
                }
                if let Some(value) = value {
                    let mut bytes = [0; 8];
                    let bytes = &mut bytes[..value.kind().width()];
                    value.write_wire(bytes);
                    e.bytes(bytes)?;
                }
                e.end_frame(body)
            }
            ObjectBody::Record { bytes, used, .. } => e.bytes(&bytes.as_slice()[..*used]),
        }
    }

    pub(crate) fn visit_declarations(
        &self,
        visit: &mut dyn FnMut(&'static metadata::Class) -> Result<(), Error>,
    ) -> Result<(), Error> {
        match &self.body {
            ObjectBody::Profile(profile) => profile.visit_declarations(visit),
            ObjectBody::Graph(graph) => graph.visit_declarations(visit),
            ObjectBody::Histogram(histogram) => histogram.visit_declarations(visit),
            ObjectBody::Standard { declaration, .. } => visit(declaration),
            ObjectBody::Native(value) => value.declarations(visit),
            ObjectBody::Record { encoder, .. } => encoder.visit_streamer_declarations(visit),
        }
    }
}

fn copy_field(record: RecordView<'_>, name: &[u8]) -> Result<crate::FieldHandle, Error> {
    record.field_named(name)?.ok_or_else(|| {
        Error::codec(
            ErrorKind::Unsupported,
            "required metadata field is unavailable",
        )
    })
}

pub(crate) fn validate_string(bytes: &[u8], c_string: bool) -> Result<(), Error> {
    if bytes.len() >= 0x4000_0000 || (c_string && bytes.contains(&0)) {
        return Err(Error::codec(
            ErrorKind::InvalidRequest,
            "invalid object name, option, or string extent",
        ));
    }
    Ok(())
}

pub(crate) fn validate_properties(properties: UserInfoProperties) -> Result<(), Error> {
    if properties.status_bits & (0xff00_0000 | (1 << 4)) != 0 {
        return Err(Error::codec(
            ErrorKind::InvalidRequest,
            "unqualified UserInfo TObject status bits",
        ));
    }
    Ok(())
}

pub(crate) fn tobject<W: Write + Seek>(
    e: &mut Encoder<'_, W>,
    properties: UserInfoProperties,
) -> io::Result<()> {
    e.tobject(properties.unique_id, properties.status_bits)
}
