//! Typed views of the same metadata records used by UserInfo.
use super::binding::{ObjectInput, Target};
use super::*;
use crate::{EncodeTarget, ScalarValue};

fn load<S: ByteSource>(
    directory: &Directory<'_, S>,
    key: &KeyDescriptor<'_>,
) -> Result<LoadedObject, Error> {
    // The standard decoder checks the class version, checksum and fields.
    let plan = directory.prepare_object(key, &DecoderRegistry::standard())?;
    directory.load_object(&plan)
}

fn field(object: &LoadedObject, name: &[u8]) -> Result<FieldHandle, Error> {
    object
        .record()
        .field_named(name)?
        .ok_or_else(|| Error::codec(ErrorKind::Unsupported, "missing metadata field"))
}

// A loaded string borrows its bytes from the budgeted record. Keeping the
// record also preserves the TObject properties and original class on copy.
#[derive(Clone)]
enum Text {
    Bytes(Vec<u8>),
    Loaded {
        object: LoadedObject,
        field: FieldHandle,
    },
}

impl Text {
    fn new(bytes: impl AsRef<[u8]>) -> Self {
        Self::Bytes(bytes.as_ref().to_vec())
    }

    fn read(object: LoadedObject, name: &[u8]) -> Result<Self, Error> {
        let field = field(&object, name)?;
        object.record().bytes(&field)?;
        Ok(Self::Loaded { object, field })
    }

    fn bytes(&self) -> &[u8] {
        match self {
            Self::Bytes(bytes) => bytes,
            Self::Loaded { object, field } => {
                object.record().bytes(field).expect("checked text field")
            }
        }
    }

    fn bind<'a>(
        &'a self,
        budget: &MemoryBudget,
        registry: &EncoderRegistry,
        new: impl FnOnce(&'a [u8]) -> ObjectInput<'a>,
    ) -> Result<BoundObject<'a>, Error> {
        match self {
            Self::Loaded { object, .. } => {
                BoundObject::from_loaded(budget, registry, object, false)
            }
            Self::Bytes(bytes) => {
                let input = new(bytes);
                let mut properties = UserInfoProperties::default();
                if matches!(input, ObjectInput::Parameter(..)) {
                    properties.status_bits = 1 << 21; // TParameter::kIsConst on construction
                }
                Target { input, properties }.bind(budget, registry)
            }
        }
    }
}

/// A ROOT `TObjString` payload. The string and the key name are independent.
#[derive(Clone)]
pub struct TObjString {
    value: Text,
}

impl TObjString {
    /// Construct a string payload from text or exact byte values.
    pub fn new(value: impl AsRef<[u8]>) -> Self {
        Self {
            value: Text::new(value),
        }
    }

    /// The exact stored payload, including any zero bytes.
    pub fn as_bytes(&self) -> &[u8] {
        self.value.bytes()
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
        Ok(Self {
            value: Text::read(load(directory, key)?, b"fString")?,
        })
    }

    fn bind<'a>(
        &'a self,
        budget: &MemoryBudget,
        registry: &EncoderRegistry,
    ) -> Result<BoundObject<'a>, Error> {
        self.value.bind(budget, registry, ObjectInput::String)
    }
}

/// A ROOT `TNamed` object with a payload name and title independent of the key.
#[derive(Clone)]
pub struct TNamed {
    name: Text,
    title: Text,
}

impl TNamed {
    pub fn new(name: impl AsRef<[u8]>, title: impl AsRef<[u8]>) -> Self {
        Self {
            name: Text::new(name),
            title: Text::new(title),
        }
    }

    pub fn name(&self) -> &[u8] {
        self.name.bytes()
    }

    pub fn title(&self) -> &[u8] {
        self.title.bytes()
    }
}

impl NamedObject for TNamed {}

impl codec::Codec for TNamed {
    const CLASS: &'static [u8] = b"TNamed";

    fn read<S: ByteSource>(
        directory: &Directory<'_, S>,
        key: &KeyDescriptor<'_>,
    ) -> Result<Self, Error> {
        let object = load(directory, key)?;
        Ok(Self {
            name: Text::read(object.clone(), b"fName")?,
            title: Text::read(object, b"fTitle")?,
        })
    }

    fn bind<'a>(
        &'a self,
        budget: &MemoryBudget,
        registry: &EncoderRegistry,
    ) -> Result<BoundObject<'a>, Error> {
        self.name.bind(budget, registry, |name| {
            ObjectInput::Named(name, self.title())
        })
    }
}

/// A named ROOT scalar. Supported Rust types are `bool`, `i32`, `i64`, `f32` and `f64`.
///
/// New `i64` values use `TParameter<Long64_t>`. The reader also accepts
/// `TParameter<long>`, widening 32-bit values exactly. Copying a loaded
/// parameter preserves its original ROOT class and declared width.
#[derive(Clone)]
pub struct TParameter<T> {
    name: Text,
    value: T,
}

impl<T: Copy> TParameter<T> {
    pub fn new(name: impl AsRef<[u8]>, value: T) -> Self {
        Self {
            name: Text::new(name),
            value,
        }
    }

    pub fn name(&self) -> &[u8] {
        self.name.bytes()
    }

    pub fn value(&self) -> T {
        self.value
    }
}

trait Parameter: Copy {
    const CLASS: &'static [u8];
    fn scalar(self) -> ScalarValue;
    fn extract(value: ScalarValue) -> Option<Self>;
}

macro_rules! parameter {
    ($ty:ty, $variant:ident, $name:literal) => {
        impl Parameter for $ty {
            const CLASS: &'static [u8] = $name;

            fn scalar(self) -> ScalarValue {
                ScalarValue::$variant(self)
            }

            fn extract(value: ScalarValue) -> Option<Self> {
                match value {
                    ScalarValue::$variant(value) => Some(value),
                    _ => None,
                }
            }
        }
    };
}

parameter!(bool, Bool, b"TParameter<bool>");
parameter!(i32, I32, b"TParameter<int>");
parameter!(i64, I64, b"TParameter<Long64_t>");
parameter!(f32, F32, b"TParameter<float>");
parameter!(f64, F64, b"TParameter<double>");

impl<T: Parameter> NamedObject for TParameter<T> {}

impl<T: Parameter> codec::Codec for TParameter<T> {
    const CLASS: &'static [u8] = T::CLASS;

    fn accepts(class: &[u8]) -> bool {
        class == T::CLASS || (T::CLASS == i64::CLASS && class == b"TParameter<long>")
    }

    fn read<S: ByteSource>(
        directory: &Directory<'_, S>,
        key: &KeyDescriptor<'_>,
    ) -> Result<Self, Error> {
        let object = load(directory, key)?;
        let scalar = object.record().scalar(&field(&object, b"fVal")?)?;
        let scalar = match (key.class_name(), scalar) {
            (b"TParameter<long>", ScalarValue::I32(n)) => ScalarValue::I64(i64::from(n)),
            _ => scalar,
        };
        let value = T::extract(scalar).ok_or_else(|| {
            Error::codec(ErrorKind::Unsupported, "unexpected parameter value type")
        })?;
        Ok(Self {
            name: Text::read(object, b"fName")?,
            value,
        })
    }

    fn bind<'a>(
        &'a self,
        budget: &MemoryBudget,
        registry: &EncoderRegistry,
    ) -> Result<BoundObject<'a>, Error> {
        self.name.bind(budget, registry, |name| {
            ObjectInput::Parameter(
                EncodeTarget::objectwise(T::CLASS, 2),
                name,
                self.value.scalar(),
            )
        })
    }
}
