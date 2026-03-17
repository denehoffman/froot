use crate::value::container::{ContainerItemSchema, ContainerSchema, parse_container_schema};

use super::{StreamerElementSchemaKind, StreamerRegistry, StreamerSchema};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InternalSupportMode {
    BuiltIn,
    Dynamic,
    Unsupported(InternalUnsupportedReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InternalUnsupportedReason {
    CustomStreamer,
    UnsupportedSchema,
}

pub(crate) fn classify_schema_support(
    schema: &StreamerSchema,
    registry: &StreamerRegistry,
) -> InternalSupportMode {
    if is_built_in_class(schema.class_name()) {
        return InternalSupportMode::BuiltIn;
    }

    if has_known_custom_streamer(schema.class_name()) {
        return InternalSupportMode::Unsupported(InternalUnsupportedReason::CustomStreamer);
    }

    if supports_dynamic_schema(schema, registry) {
        InternalSupportMode::Dynamic
    } else {
        InternalSupportMode::Unsupported(InternalUnsupportedReason::UnsupportedSchema)
    }
}

pub(crate) fn is_built_in_class(class_name: &str) -> bool {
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

pub(crate) fn has_known_custom_streamer(class_name: &str) -> bool {
    matches!(class_name, "TDatime")
}

pub(crate) fn supports_dynamic_schema(
    schema: &StreamerSchema,
    registry: &StreamerRegistry,
) -> bool {
    schema
        .elements()
        .iter()
        .all(|element| match element.kind() {
            StreamerElementSchemaKind::BasicType | StreamerElementSchemaKind::String => true,
            StreamerElementSchemaKind::Base { .. } if element.name() == "TObject" => true,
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
            StreamerElementSchemaKind::Stl { stl_type, .. } => {
                supported_dynamic_stl_type(*stl_type, element.type_name(), registry)
            }
            StreamerElementSchemaKind::BasicPointer { .. }
            | StreamerElementSchemaKind::ObjectPointer => false,
        })
}

fn supported_dynamic_stl_type(stl_type: i32, type_name: &str, registry: &StreamerRegistry) -> bool {
    parse_container_schema(type_name)
        .filter(|schema| schema.stl_type() == stl_type)
        .is_some_and(|schema| supported_dynamic_container_schema(&schema, registry))
}

fn supported_dynamic_container_schema(
    schema: &ContainerSchema<'_>,
    registry: &StreamerRegistry,
) -> bool {
    schema
        .codec()
        .supports_recursive_items(schema.args(), &mut |item| {
            supported_dynamic_container_item(item, registry)
        })
}

fn supported_dynamic_container_item(
    item: &ContainerItemSchema<'_>,
    registry: &StreamerRegistry,
) -> bool {
    match item {
        ContainerItemSchema::Primitive(_) | ContainerItemSchema::String => true,
        ContainerItemSchema::Object(class_name) => registry
            .versions(class_name)
            .and_then(|versions| versions.last().copied())
            .and_then(|version| registry.get_exact(class_name, i32::from(version)))
            .is_some_and(|nested_schema| supports_dynamic_schema(nested_schema, registry)),
        ContainerItemSchema::Container(schema) => {
            if let Some(item) = schema.vector_item() {
                supported_dynamic_nested_container_item(item, registry)
            } else {
                false
            }
        }
    }
}

fn supported_dynamic_nested_container_item(
    item: &ContainerItemSchema<'_>,
    registry: &StreamerRegistry,
) -> bool {
    match item {
        ContainerItemSchema::Container(schema) => {
            if let Some(item) = schema.vector_item() {
                supported_dynamic_nested_container_item(item, registry)
            } else {
                false
            }
        }
        other => supported_dynamic_container_item(other, registry),
    }
}

fn nested_class_name(type_name: &str) -> Option<&str> {
    let trimmed = type_name.trim().trim_end_matches('*').trim();
    if trimmed.is_empty() || trimmed == "BASE" {
        None
    } else {
        Some(trimmed)
    }
}
