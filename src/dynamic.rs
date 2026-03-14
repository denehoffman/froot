/// Dynamically decoded ROOT object described by `TStreamerInfo`.
#[derive(Clone, Debug, PartialEq)]
pub struct DynamicObject {
    pub(crate) class_name: String,
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) fields: Vec<DynamicField>,
}

impl DynamicObject {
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
}

/// Dynamically decoded field from an auto-streamed ROOT object.
#[derive(Clone, Debug, PartialEq)]
pub struct DynamicField {
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) value: DynamicValue,
}

impl DynamicField {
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
}

impl DynamicValue {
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
            | Self::Array(_) => None,
        }
    }
}
