use crate::rootio::streamer::{
    StreamerElementSchema, StreamerElementSchemaKind, StreamerRegistry, StreamerSchema,
};

/// Parsed `TStreamerInfo` metadata for one ROOT class version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamerInfo {
    class_name: String,
    version: i32,
    checksum: u32,
    elements: Vec<StreamerElement>,
}

impl StreamerInfo {
    /// Creates one class schema description.
    #[must_use]
    pub fn new(
        class_name: impl Into<String>,
        version: i32,
        checksum: u32,
        elements: Vec<StreamerElement>,
    ) -> Self {
        Self {
            class_name: class_name.into(),
            version,
            checksum,
            elements,
        }
    }

    #[must_use]
    pub fn class_name(&self) -> &str {
        &self.class_name
    }

    #[must_use]
    pub fn version(&self) -> i32 {
        self.version
    }

    #[must_use]
    pub fn checksum(&self) -> u32 {
        self.checksum
    }

    #[must_use]
    pub fn elements(&self) -> &[StreamerElement] {
        &self.elements
    }

    pub(crate) fn from_registry(registry: &StreamerRegistry) -> Vec<Self> {
        registry.iter().map(Self::from_schema).collect()
    }

    pub(crate) fn into_schema(self) -> StreamerSchema {
        StreamerSchema::new(
            self.class_name,
            self.version,
            self.checksum,
            self.elements
                .into_iter()
                .map(StreamerElement::into_schema)
                .collect(),
        )
    }

    fn from_schema(schema: &StreamerSchema) -> Self {
        Self {
            class_name: schema.class_name().to_owned(),
            version: schema.version(),
            checksum: schema.checksum(),
            elements: schema
                .elements()
                .iter()
                .map(StreamerElement::from_schema)
                .collect(),
        }
    }
}

/// Parsed `TStreamerElement` metadata for one member/base entry in a class schema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamerElement {
    class_name: String,
    name: String,
    title: String,
    type_code: i32,
    type_name: String,
    size: i32,
    array_length: i32,
    array_dim: i32,
    max_index: [i32; 5],
    kind: StreamerElementKind,
}

impl StreamerElement {
    /// Creates one streamer element description.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        class_name: impl Into<String>,
        name: impl Into<String>,
        title: impl Into<String>,
        type_code: i32,
        type_name: impl Into<String>,
        size: i32,
        array_length: i32,
        array_dim: i32,
        max_index: [i32; 5],
        kind: StreamerElementKind,
    ) -> Self {
        Self {
            class_name: class_name.into(),
            name: name.into(),
            title: title.into(),
            type_code,
            type_name: type_name.into(),
            size,
            array_length,
            array_dim,
            max_index,
            kind,
        }
    }

    #[must_use]
    pub fn class_name(&self) -> &str {
        &self.class_name
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    #[must_use]
    pub fn type_code(&self) -> i32 {
        self.type_code
    }

    #[must_use]
    pub fn type_name(&self) -> &str {
        &self.type_name
    }

    #[must_use]
    pub fn size(&self) -> i32 {
        self.size
    }

    #[must_use]
    pub fn array_length(&self) -> i32 {
        self.array_length
    }

    #[must_use]
    pub fn array_dim(&self) -> i32 {
        self.array_dim
    }

    #[must_use]
    pub fn max_index(&self) -> &[i32; 5] {
        &self.max_index
    }

    #[must_use]
    pub fn kind(&self) -> &StreamerElementKind {
        &self.kind
    }

    fn from_schema(schema: &StreamerElementSchema) -> Self {
        Self {
            class_name: schema.class_name().to_owned(),
            name: schema.name().to_owned(),
            title: schema.title().to_owned(),
            type_code: schema.type_code(),
            type_name: schema.type_name().to_owned(),
            size: schema.size(),
            array_length: schema.array_length(),
            array_dim: schema.array_dim(),
            max_index: *schema.max_index(),
            kind: StreamerElementKind::from_schema(schema.kind()),
        }
    }

    fn into_schema(self) -> StreamerElementSchema {
        StreamerElementSchema::new(
            self.class_name,
            self.name,
            self.title,
            self.type_code,
            self.type_name,
            self.size,
            self.array_length,
            self.array_dim,
            self.max_index,
            self.kind.into_schema(),
        )
    }
}

/// High-level kind for one parsed streamer element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamerElementKind {
    Base {
        base_version: i32,
    },
    BasicType,
    BasicPointer {
        count_name: String,
        count_class: String,
        count_version: i32,
    },
    Object,
    ObjectAny,
    ObjectPointer,
    String,
    Stl {
        stl_type: i32,
        c_type: i32,
    },
}

impl StreamerElementKind {
    fn from_schema(kind: &StreamerElementSchemaKind) -> Self {
        match kind {
            StreamerElementSchemaKind::Base { base_version } => Self::Base {
                base_version: *base_version,
            },
            StreamerElementSchemaKind::BasicType => Self::BasicType,
            StreamerElementSchemaKind::BasicPointer {
                count_name,
                count_class,
                count_version,
            } => Self::BasicPointer {
                count_name: count_name.clone(),
                count_class: count_class.clone(),
                count_version: *count_version,
            },
            StreamerElementSchemaKind::Object => Self::Object,
            StreamerElementSchemaKind::ObjectAny => Self::ObjectAny,
            StreamerElementSchemaKind::ObjectPointer => Self::ObjectPointer,
            StreamerElementSchemaKind::String => Self::String,
            StreamerElementSchemaKind::Stl { stl_type, c_type } => Self::Stl {
                stl_type: *stl_type,
                c_type: *c_type,
            },
        }
    }

    fn into_schema(self) -> StreamerElementSchemaKind {
        match self {
            Self::Base { base_version } => StreamerElementSchemaKind::Base { base_version },
            Self::BasicType => StreamerElementSchemaKind::BasicType,
            Self::BasicPointer {
                count_name,
                count_class,
                count_version,
            } => StreamerElementSchemaKind::BasicPointer {
                count_name,
                count_class,
                count_version,
            },
            Self::Object => StreamerElementSchemaKind::Object,
            Self::ObjectAny => StreamerElementSchemaKind::ObjectAny,
            Self::ObjectPointer => StreamerElementSchemaKind::ObjectPointer,
            Self::String => StreamerElementSchemaKind::String,
            Self::Stl { stl_type, c_type } => StreamerElementSchemaKind::Stl { stl_type, c_type },
        }
    }
}
