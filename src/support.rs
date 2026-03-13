use crate::error::has_known_custom_streamer;
use crate::rootio::streamer::{StreamerElementSchemaKind, StreamerRegistry, StreamerSchema};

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
                mode: support_mode(schema, registry),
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

fn support_mode(schema: &StreamerSchema, registry: &StreamerRegistry) -> SupportMode {
    if is_built_in_class(schema.class_name()) {
        return SupportMode::BuiltIn;
    }

    if has_known_custom_streamer(schema.class_name()) {
        return SupportMode::Unsupported(UnsupportedSupportReason::CustomStreamer);
    }

    if supports_dynamic_schema(schema, registry) {
        SupportMode::Dynamic
    } else {
        SupportMode::Unsupported(UnsupportedSupportReason::UnsupportedSchema)
    }
}

fn is_built_in_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "TNamed"
            | "TDirectoryFile"
            | "TTree"
            | "TObjString"
            | "TObjArray"
            | "TClonesArray"
            | "TList"
            | "TMap"
            | "TBranch"
            | "TLeaf"
            | "TLeafB"
            | "TLeafC"
            | "TLeafD"
            | "TLeafElement"
            | "TLeafF"
            | "TLeafI"
            | "TLeafL"
            | "TLeafO"
            | "TLeafS"
    )
}

fn supports_dynamic_schema(schema: &StreamerSchema, registry: &StreamerRegistry) -> bool {
    schema
        .elements()
        .iter()
        .all(|element| match element.kind() {
            StreamerElementSchemaKind::BasicType | StreamerElementSchemaKind::String => true,
            StreamerElementSchemaKind::Base { base_version } => registry
                .get_exact(element.name(), *base_version)
                .is_some_and(|base| supports_dynamic_schema(base, registry)),
            StreamerElementSchemaKind::Object | StreamerElementSchemaKind::ObjectAny => {
                nested_class_name(element.type_name())
                    .and_then(|nested| {
                        registry
                            .versions(nested)
                            .and_then(|versions| versions.last().copied())
                            .and_then(|version| registry.get_exact(nested, i32::from(version)))
                    })
                    .is_some_and(|nested| supports_dynamic_schema(nested, registry))
            }
            StreamerElementSchemaKind::BasicPointer { .. }
            | StreamerElementSchemaKind::ObjectPointer
            | StreamerElementSchemaKind::Stl { .. } => false,
        })
}

fn nested_class_name(type_name: &str) -> Option<&str> {
    let trimmed = type_name.trim().trim_end_matches('*').trim();
    if trimmed.is_empty() || trimmed == "BASE" {
        None
    } else {
        Some(trimmed)
    }
}
