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

    pub(crate) fn from_registry<F>(registry: &StreamerRegistry, decoder_lookup: F) -> Vec<Self>
    where
        F: Fn(&str, i16) -> (bool, Vec<i16>),
    {
        registry
            .iter()
            .map(|schema| Self {
                class_name: schema.class_name().to_owned(),
                version: schema.version(),
                mode: SupportMode::from_internal(
                    classify_schema_support(schema, registry),
                    decoder_lookup(
                        schema.class_name(),
                        i16::try_from(schema.version()).unwrap_or(i16::MAX),
                    ),
                ),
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
    /// Decoded through a user-registered custom object decoder.
    CustomDecoder,
    /// Not currently supported.
    Unsupported(UnsupportedSupportReason),
}

/// Reason why a file-advertised class version is not currently supported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnsupportedSupportReason {
    CustomStreamer,
    UnsupportedSchema,
    RegisteredDecoder { available_versions: Vec<i16> },
}

impl SupportMode {
    fn from_internal(
        mode: InternalSupportMode,
        (has_exact_decoder, decoder_versions): (bool, Vec<i16>),
    ) -> Self {
        match mode {
            InternalSupportMode::BuiltIn => Self::BuiltIn,
            InternalSupportMode::Dynamic => Self::Dynamic,
            InternalSupportMode::Unsupported(reason) => {
                if has_exact_decoder {
                    Self::CustomDecoder
                } else if !decoder_versions.is_empty() {
                    Self::Unsupported(UnsupportedSupportReason::RegisteredDecoder {
                        available_versions: decoder_versions,
                    })
                } else {
                    Self::Unsupported(match reason {
                        InternalUnsupportedReason::CustomStreamer => {
                            UnsupportedSupportReason::CustomStreamer
                        }
                        InternalUnsupportedReason::UnsupportedSchema => {
                            UnsupportedSupportReason::UnsupportedSchema
                        }
                    })
                }
            }
        }
    }
}
