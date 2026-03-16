use crate::{Error, ErrorContext, ExpectedType, FoundType, Result};

/// Trait for decoding a typed value from a [`DynamicObject`].
///
/// This is the typed adapter layer over schema-driven ROOT object decoding.
/// It is the canonical trait used by `cast()`-style helpers across dynamic
/// objects, top-level objects, tree object branches, `TClonesArray` items, and
/// selection entries.
///
/// ```no_run
/// struct Particle {
///     pt: f64,
///     label: String,
/// }
///
/// impl froot::FromDynamicObject for Particle {
///     fn from_dynamic_object(object: &froot::DynamicObject) -> froot::Result<Self> {
///         Ok(Self {
///             pt: object.get("pt")?,
///             label: object.get("label")?,
///         })
///     }
/// }
///
/// # let object: froot::DynamicObject = todo!();
/// let particle = object.cast::<Particle>()?;
/// # let _ = particle;
/// # Ok::<(), froot::Error>(())
/// ```
pub trait FromDynamicObject: Sized {
    /// Decodes one typed value from a dynamic object.
    fn from_dynamic_object(object: &DynamicObject) -> Result<Self>;
}

/// Trait for encoding a typed value into a [`DynamicObject`].
///
/// This is the in-memory value-side companion to [`FromDynamicObject`]. It is
/// intended to be the typed adapter surface that future derive macros and
/// higher-level writer APIs can target, without committing this step to any
/// particular ROOT on-disk encoding yet.
pub trait ToDynamicObject {
    /// Encodes one typed value into a dynamic object.
    fn to_dynamic_object(&self) -> Result<DynamicObject>;
}

/// Dynamically decoded ROOT object described by `TStreamerInfo`.
#[derive(Clone, Debug, PartialEq)]
pub struct DynamicObject {
    pub(crate) class_name: String,
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) fields: Vec<DynamicField>,
}

impl DynamicObject {
    /// Creates a dynamic object from explicit metadata and decoded fields.
    #[must_use]
    pub fn new(
        class_name: impl Into<String>,
        name: impl Into<String>,
        title: impl Into<String>,
        fields: Vec<DynamicField>,
    ) -> Self {
        Self {
            class_name: class_name.into(),
            name: name.into(),
            title: title.into(),
            fields,
        }
    }

    /// Returns the ROOT class name declared by the streamer schema.
    #[must_use]
    pub fn class_name(&self) -> &str {
        &self.class_name
    }

    /// Returns the object name from the containing key metadata.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the object title from the containing key metadata.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the decoded field list in schema order.
    #[must_use]
    pub fn fields(&self) -> &[DynamicField] {
        &self.fields
    }

    /// Returns one decoded field by its schema name.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&DynamicField> {
        self.fields.iter().find(|field| field.name() == name)
    }

    /// Decodes one scalar or string field by name.
    pub fn get<T>(&self, name: &str) -> Result<T>
    where
        T: DynamicFieldValue,
    {
        let field = self.get_field(name)?;

        T::decode(field.value()).ok_or_else(|| Error::SchemaMismatch {
            expected: T::expected_type(),
            found: found_dynamic_type(field.value()),
            context: Box::new(self.field_context(name)),
        })
    }

    /// Converts this dynamic object into a user type through
    /// [`FromDynamicObject`].
    ///
    /// ```no_run
    /// struct Particle {
    ///     pt: f64,
    /// }
    ///
    /// impl froot::FromDynamicObject for Particle {
    ///     fn from_dynamic_object(object: &froot::DynamicObject) -> froot::Result<Self> {
    ///         Ok(Self {
    ///             pt: object.get("pt")?,
    ///         })
    ///     }
    /// }
    ///
    /// # let object: froot::DynamicObject = todo!();
    /// let particle: Particle = object.cast()?;
    /// # let _ = particle;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn cast<T>(&self) -> Result<T>
    where
        T: FromDynamicObject,
    {
        T::from_dynamic_object(self)
    }

    /// Decodes one fixed-length array field by name.
    pub fn get_array<T, const N: usize>(&self, name: &str) -> Result<[T; N]>
    where
        T: DynamicFieldValue,
    {
        let field = self.get_field(name)?;
        let values = field
            .value()
            .as_array()
            .ok_or_else(|| Error::SchemaMismatch {
                expected: expected_array_type::<T, N>(),
                found: found_dynamic_type(field.value()),
                context: Box::new(self.field_context(name)),
            })?;

        let values = decode_array_values::<T>(values, name, self)?;
        let found_len = values.len();

        values
            .try_into()
            .map_err(|_: Vec<T>| Error::SchemaMismatch {
                expected: expected_array_type::<T, N>(),
                found: FoundType::Description(format!("dynamic array of length {found_len}")),
                context: Box::new(self.field_context(name)),
            })
    }

    /// Decodes one array field into a `Vec` by name.
    pub fn get_vec<T>(&self, name: &str) -> Result<Vec<T>>
    where
        T: DynamicFieldValue,
    {
        let field = self.get_field(name)?;
        let values = match field.value() {
            DynamicValue::Array(values) | DynamicValue::Vector(values) => values.as_slice(),
            _ => {
                return Err(Error::SchemaMismatch {
                    expected: expected_vec_type::<T>(),
                    found: found_dynamic_type(field.value()),
                    context: Box::new(self.field_context(name)),
                });
            }
        };

        decode_array_values::<T>(values, name, self)
    }

    /// Returns one nested dynamic object field by name.
    pub fn get_object(&self, name: &str) -> Result<&DynamicObject> {
        let field = self.get_field(name)?;

        field
            .value()
            .as_object()
            .ok_or_else(|| Error::SchemaMismatch {
                expected: ExpectedType::Description("dynamic object".to_owned()),
                found: found_dynamic_type(field.value()),
                context: Box::new(self.field_context(name)),
            })
    }

    /// Returns one decoded STL map field by name.
    pub fn get_map(&self, name: &str) -> Result<&[(DynamicValue, DynamicValue)]> {
        let field = self.get_field(name)?;

        field.value().as_map().ok_or_else(|| Error::SchemaMismatch {
            expected: ExpectedType::Description("dynamic STL map".to_owned()),
            found: found_dynamic_type(field.value()),
            context: Box::new(self.field_context(name)),
        })
    }

    fn get_field(&self, name: &str) -> Result<&DynamicField> {
        self.field(name).ok_or_else(|| Error::MissingPath {
            path: name.to_owned(),
            context: Box::new(self.field_context(name)),
        })
    }

    fn field_context(&self, name: &str) -> ErrorContext {
        let context = ErrorContext::default().with_class_name(self.class_name.clone());
        let context = if self.name.is_empty() {
            context
        } else {
            context.with_object_path(self.name.clone())
        };
        context.with_branch_path(name.to_owned())
    }
}

/// Dynamically decoded field from an auto-streamed ROOT object.
#[derive(Clone, Debug, PartialEq)]
pub struct DynamicField {
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) value: DynamicValue,
}

impl DynamicField {
    /// Creates a dynamic field from explicit metadata and value.
    #[must_use]
    pub fn new(name: impl Into<String>, title: impl Into<String>, value: DynamicValue) -> Self {
        Self {
            name: name.into(),
            title: title.into(),
            value,
        }
    }

    /// Returns the field name from `TStreamerElement`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the field title from `TStreamerElement`.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the decoded field value.
    #[must_use]
    pub fn value(&self) -> &DynamicValue {
        &self.value
    }
}

/// Dynamically decoded value from an auto-streamed ROOT object.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DynamicValue {
    Bool(bool),
    Int8(i8),
    UInt8(u8),
    Int16(i16),
    UInt16(u16),
    Int32(i32),
    UInt32(u32),
    Int64(i64),
    UInt64(u64),
    Float32(f32),
    Float64(f64),
    String(String),
    Object(Box<DynamicObject>),
    Array(Vec<DynamicValue>),
    Vector(Vec<DynamicValue>),
    Map(Vec<(DynamicValue, DynamicValue)>),
}

impl DynamicValue {
    /// Creates a dynamic value representing an STL vector field.
    #[must_use]
    pub fn stl_vector(values: Vec<DynamicValue>) -> Self {
        Self::Vector(values)
    }

    /// Returns the nested dynamic object when this value is an object field.
    #[must_use]
    pub fn as_object(&self) -> Option<&DynamicObject> {
        match self {
            Self::Object(object) => Some(object),
            Self::Bool(_)
            | Self::Int8(_)
            | Self::UInt8(_)
            | Self::Int16(_)
            | Self::UInt16(_)
            | Self::Int32(_)
            | Self::UInt32(_)
            | Self::Int64(_)
            | Self::UInt64(_)
            | Self::Float32(_)
            | Self::Float64(_)
            | Self::String(_)
            | Self::Array(_)
            | Self::Vector(_)
            | Self::Map(_) => None,
        }
    }

    /// Returns the element slice when this value is an array field.
    #[must_use]
    pub fn as_array(&self) -> Option<&[DynamicValue]> {
        match self {
            Self::Array(values) => Some(values),
            Self::Bool(_)
            | Self::Int8(_)
            | Self::UInt8(_)
            | Self::Int16(_)
            | Self::UInt16(_)
            | Self::Int32(_)
            | Self::UInt32(_)
            | Self::Int64(_)
            | Self::UInt64(_)
            | Self::Float32(_)
            | Self::Float64(_)
            | Self::String(_)
            | Self::Object(_)
            | Self::Vector(_)
            | Self::Map(_) => None,
        }
    }

    /// Returns the element slice when this value is an STL vector field.
    #[must_use]
    pub fn as_vector(&self) -> Option<&[DynamicValue]> {
        match self {
            Self::Vector(values) => Some(values),
            Self::Bool(_)
            | Self::Int8(_)
            | Self::UInt8(_)
            | Self::Int16(_)
            | Self::UInt16(_)
            | Self::Int32(_)
            | Self::UInt32(_)
            | Self::Int64(_)
            | Self::UInt64(_)
            | Self::Float32(_)
            | Self::Float64(_)
            | Self::String(_)
            | Self::Object(_)
            | Self::Array(_)
            | Self::Map(_) => None,
        }
    }

    /// Returns the entry slice when this value is an STL map field.
    #[must_use]
    pub fn as_map(&self) -> Option<&[(DynamicValue, DynamicValue)]> {
        match self {
            Self::Map(entries) => Some(entries),
            Self::Bool(_)
            | Self::Int8(_)
            | Self::UInt8(_)
            | Self::Int16(_)
            | Self::UInt16(_)
            | Self::Int32(_)
            | Self::UInt32(_)
            | Self::Int64(_)
            | Self::UInt64(_)
            | Self::Float32(_)
            | Self::Float64(_)
            | Self::String(_)
            | Self::Object(_)
            | Self::Array(_)
            | Self::Vector(_) => None,
        }
    }
}

macro_rules! impl_dynamic_value_from {
    ($ty:ty, $variant:ident) => {
        impl From<$ty> for DynamicValue {
            fn from(value: $ty) -> Self {
                Self::$variant(value)
            }
        }
    };
}

impl_dynamic_value_from!(bool, Bool);
impl_dynamic_value_from!(i8, Int8);
impl_dynamic_value_from!(u8, UInt8);
impl_dynamic_value_from!(i16, Int16);
impl_dynamic_value_from!(u16, UInt16);
impl_dynamic_value_from!(i32, Int32);
impl_dynamic_value_from!(u32, UInt32);
impl_dynamic_value_from!(i64, Int64);
impl_dynamic_value_from!(u64, UInt64);
impl_dynamic_value_from!(f32, Float32);
impl_dynamic_value_from!(f64, Float64);

impl From<String> for DynamicValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for DynamicValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<DynamicObject> for DynamicValue {
    fn from(value: DynamicObject) -> Self {
        Self::Object(Box::new(value))
    }
}

impl From<Vec<DynamicValue>> for DynamicValue {
    fn from(value: Vec<DynamicValue>) -> Self {
        Self::Array(value)
    }
}

/// Marker trait for scalar and string values that can be read from a
/// [`DynamicObject`].
pub trait DynamicFieldValue: private::Sealed + Sized {
    #[doc(hidden)]
    fn expected_type() -> ExpectedType;

    #[doc(hidden)]
    fn decode(value: &DynamicValue) -> Option<Self>;
}

fn expected_array_type<T, const N: usize>() -> ExpectedType
where
    T: DynamicFieldValue,
{
    ExpectedType::Description(format!("[{}; {N}]", T::expected_type()))
}

fn expected_vec_type<T>() -> ExpectedType
where
    T: DynamicFieldValue,
{
    ExpectedType::Description(format!("Vec<{}>", T::expected_type()))
}

fn decode_array_values<T>(
    values: &[DynamicValue],
    name: &str,
    object: &DynamicObject,
) -> Result<Vec<T>>
where
    T: DynamicFieldValue,
{
    values
        .iter()
        .map(|value| {
            T::decode(value).ok_or_else(|| Error::SchemaMismatch {
                expected: expected_vec_type::<T>(),
                found: found_dynamic_type(value),
                context: Box::new(object.field_context(name)),
            })
        })
        .collect()
}

fn found_dynamic_type(value: &DynamicValue) -> FoundType {
    match value {
        DynamicValue::Bool(_) => FoundType::Primitive("Bool_t".to_owned()),
        DynamicValue::Int8(_) => FoundType::Primitive("Char_t".to_owned()),
        DynamicValue::UInt8(_) => FoundType::Primitive("UChar_t".to_owned()),
        DynamicValue::Int16(_) => FoundType::Primitive("Short_t".to_owned()),
        DynamicValue::UInt16(_) => FoundType::Primitive("UShort_t".to_owned()),
        DynamicValue::Int32(_) => FoundType::Primitive("Int_t".to_owned()),
        DynamicValue::UInt32(_) => FoundType::Primitive("UInt_t".to_owned()),
        DynamicValue::Int64(_) => FoundType::Primitive("Long64_t".to_owned()),
        DynamicValue::UInt64(_) => FoundType::Primitive("ULong64_t".to_owned()),
        DynamicValue::Float32(_) => FoundType::Primitive("Float_t".to_owned()),
        DynamicValue::Float64(_) => FoundType::Primitive("Double_t".to_owned()),
        DynamicValue::String(_) => FoundType::Description("String".to_owned()),
        DynamicValue::Object(object) => FoundType::RootClass(object.class_name().to_owned()),
        DynamicValue::Array(_) => FoundType::Description("dynamic array".to_owned()),
        DynamicValue::Vector(_) => FoundType::Description("dynamic STL vector".to_owned()),
        DynamicValue::Map(_) => FoundType::Description("dynamic STL map".to_owned()),
    }
}

macro_rules! impl_dynamic_field_value {
    ($ty:ty, $variant:ident) => {
        impl private::Sealed for $ty {}

        impl DynamicFieldValue for $ty {
            fn expected_type() -> ExpectedType {
                ExpectedType::Rust(stringify!($ty))
            }

            fn decode(value: &DynamicValue) -> Option<Self> {
                match value {
                    DynamicValue::$variant(inner) => Some(*inner),
                    _ => None,
                }
            }
        }
    };
}

impl_dynamic_field_value!(bool, Bool);
impl_dynamic_field_value!(i8, Int8);
impl_dynamic_field_value!(u8, UInt8);
impl_dynamic_field_value!(i16, Int16);
impl_dynamic_field_value!(u16, UInt16);
impl_dynamic_field_value!(i32, Int32);
impl_dynamic_field_value!(u32, UInt32);
impl_dynamic_field_value!(i64, Int64);
impl_dynamic_field_value!(u64, UInt64);
impl_dynamic_field_value!(f32, Float32);
impl_dynamic_field_value!(f64, Float64);

impl private::Sealed for String {}

impl DynamicFieldValue for String {
    fn expected_type() -> ExpectedType {
        ExpectedType::Rust("String")
    }

    fn decode(value: &DynamicValue) -> Option<Self> {
        match value {
            DynamicValue::String(inner) => Some(inner.clone()),
            _ => None,
        }
    }
}

mod private {
    pub trait Sealed {}
}
