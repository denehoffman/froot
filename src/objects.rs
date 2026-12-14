//! Named ROOT objects and the payloads shared with tree metadata.
//!
//! Read an object with [`Directory::object`] or write one with
//! [`write_object`](crate::WritableDirectory::write_object).
pub(crate) mod binding;
pub(crate) mod declaration;
use crate::io::ByteSource;
pub use crate::value::LoadedObject;
use crate::{
    DecoderRegistry, Directory, EncoderRegistry, Error, ErrorKind, FieldHandle, KeyDescriptor,
    MemoryBudget,
};
use binding::BoundObject;
pub use binding::UserInfoProperties;
mod histogram;
pub use histogram::Th1D;

/// A type supported by the everyday named-object reader and writer.
#[allow(private_bounds)]
pub trait NamedObject: codec::Codec {}

mod codec {
    use super::*;

    pub(crate) trait Codec: Sized {
        const CLASS: &'static [u8];

        fn read<S: ByteSource>(
            directory: &Directory<'_, S>,
            key: &KeyDescriptor<'_>,
        ) -> Result<Self, Error>;

        fn bind<'a>(
            &'a self,
            budget: &MemoryBudget,
            registry: &EncoderRegistry,
        ) -> Result<BoundObject<'a>, Error>;
    }
}

pub(crate) fn decode<T: NamedObject, S: ByteSource>(
    directory: &Directory<'_, S>,
    key: &KeyDescriptor<'_>,
) -> Result<T, Error> {
    if key.class_name() != T::CLASS {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "stored class differs from requested object type",
            key.offset(),
            u64::from(key.record_bytes()),
        ));
    }
    T::read(directory, key)
}

/// A ROOT `TObjString` payload. The string and the key name are independent.
#[derive(Clone)]
pub struct TObjString {
    value: StringValue,
}

#[derive(Clone)]
enum StringValue {
    Bytes(Vec<u8>),
    Loaded {
        object: LoadedObject,
        field: FieldHandle,
    },
}

impl TObjString {
    /// Construct a string payload from text or exact byte values.
    pub fn new(value: impl AsRef<[u8]>) -> Self {
        Self {
            value: StringValue::Bytes(value.as_ref().to_vec()),
        }
    }

    /// The exact stored payload, including any zero bytes.
    pub fn as_bytes(&self) -> &[u8] {
        match &self.value {
            StringValue::Bytes(bytes) => bytes,
            StringValue::Loaded { object, field } => object
                .record()
                .bytes(field)
                .expect("checked TObjString field"),
        }
    }

    /// Interpret the payload as UTF-8.
    pub fn as_str(&self) -> Result<&str, Error> {
        crate::strings::utf8(self.as_bytes())
    }
}

impl NamedObject for TObjString {}

impl codec::Codec for TObjString {
    const CLASS: &'static [u8] = b"TObjString";

    fn read<S: ByteSource>(
        directory: &Directory<'_, S>,
        key: &KeyDescriptor<'_>,
    ) -> Result<Self, Error> {
        let registry = DecoderRegistry::standard();
        let plan = directory.prepare_object(key, &registry)?;
        if plan.source_class().version() != 1 {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "unsupported TObjString class version",
                key.offset(),
                0,
            ));
        }
        let object = directory.load_object(&plan)?;
        let field = object.record().field_named(b"fString")?.ok_or_else(|| {
            Error::codec(ErrorKind::Unsupported, "missing TObjString string field")
        })?;
        object.record().bytes(&field)?;
        Ok(Self {
            value: StringValue::Loaded { object, field },
        })
    }

    fn bind<'a>(
        &'a self,
        budget: &MemoryBudget,
        registry: &EncoderRegistry,
    ) -> Result<BoundObject<'a>, Error> {
        match &self.value {
            StringValue::Loaded { object, .. } => {
                BoundObject::from_loaded(budget, registry, object, false)
            }
            StringValue::Bytes(bytes) => {
                BoundObject::bind_string(bytes, UserInfoProperties::default(), budget, registry)
            }
        }
    }
}
