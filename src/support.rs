use crate::rootio::streamer::{
    InternalSupportMode, InternalUnsupportedReason, StreamerRegistry, classify_schema_support,
};

/// File-local support metadata for one ROOT class version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassSupport {
    class_name: String,
    version: i32,
    mode: SupportMode,
}

impl ClassSupport {
    #[must_use]
    pub fn class_name(&self) -> &str {
        &self.class_name
    }

    #[must_use]
    pub fn version(&self) -> i32 {
        self.version
    }

    #[must_use]
    pub fn mode(&self) -> &SupportMode {
        &self.mode
    }

    pub(crate) fn from_registry(registry: &StreamerRegistry) -> Vec<Self> {
        registry
            .iter()
            .map(|schema| Self {
                class_name: schema.class_name().to_owned(),
                version: schema.version(),
                mode: SupportMode::from_internal(classify_schema_support(schema, registry)),
            })
            .collect()
    }
}

/// High-level decode mode for a ROOT class version advertised by a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SupportMode {
    /// Decoded through a built-in handwritten codec/reader path.
    BuiltIn,
    /// Decoded through the schema-driven dynamic object path.
    Dynamic,
    /// Not currently supported.
    Unsupported(UnsupportedSupportReason),
}

/// Reason why a file-advertised class version is not currently supported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnsupportedSupportReason {
    CustomStreamer,
    UnsupportedSchema,
}

impl SupportMode {
    fn from_internal(mode: InternalSupportMode) -> Self {
        match mode {
            InternalSupportMode::BuiltIn => Self::BuiltIn,
            InternalSupportMode::Dynamic => Self::Dynamic,
            InternalSupportMode::Unsupported(reason) => Self::Unsupported(match reason {
                InternalUnsupportedReason::CustomStreamer => {
                    UnsupportedSupportReason::CustomStreamer
                }
                InternalUnsupportedReason::UnsupportedSchema => {
                    UnsupportedSupportReason::UnsupportedSchema
                }
            }),
        }
    }
}
