use crate::dynamic::{DynamicField, DynamicObject, DynamicValue};
use crate::value::container::{ContainerItemSchema, parse_container_schema};
use crate::{Error, ErrorContext, Result, UnsupportedKind};

use super::{StreamerElementSchema, StreamerElementSchemaKind, StreamerRegistry, StreamerSchema};

pub(super) fn validate_dynamic_object_against_schema(
    object: &DynamicObject,
    schema: &StreamerSchema,
    registry: &StreamerRegistry,
) -> Result<()> {
    let mut field_index = 0_usize;
    validate_dynamic_object_against_schema_elements(object, schema, registry, &mut field_index)?;

    if field_index != object.fields().len() {
        return Err(dynamic_object_schema_error(
            object,
            format!(
                "field count does not match registered schema for `{}`",
                schema.class_name()
            ),
        ));
    }
    Ok(())
}

fn validate_dynamic_object_against_schema_elements(
    object: &DynamicObject,
    schema: &StreamerSchema,
    registry: &StreamerRegistry,
    field_index: &mut usize,
) -> Result<()> {
    for element in schema.elements() {
        match element.kind() {
            StreamerElementSchemaKind::Base { .. } if element.name() == "TObject" => {
                if let Some(field) = object.fields().get(*field_index)
                    && field.name() == "fUniqueID"
                {
                    validate_tobject_field(object, field, "fUniqueID")?;
                    *field_index += 1;
                }
                if let Some(field) = object.fields().get(*field_index)
                    && field.name() == "fBits"
                {
                    validate_tobject_field(object, field, "fBits")?;
                    *field_index += 1;
                }
                continue;
            }
            StreamerElementSchemaKind::Base { base_version } => {
                let Some(base_schema) = registry.get_exact(element.name(), *base_version) else {
                    return Err(dynamic_object_schema_error(
                        object,
                        format!(
                            "field `{}` refers to base class `{}` without a registered schema",
                            element.name(),
                            element.name()
                        ),
                    ));
                };
                validate_dynamic_object_against_schema_elements(
                    object,
                    base_schema,
                    registry,
                    field_index,
                )?;
                continue;
            }
            StreamerElementSchemaKind::BasicPointer { .. }
            | StreamerElementSchemaKind::ObjectPointer => {
                return Err(dynamic_object_schema_error(
                    object,
                    format!(
                        "registered schema for `{}` uses unsupported writer element kind on field `{}`",
                        schema.class_name(),
                        element.name()
                    ),
                ));
            }
            StreamerElementSchemaKind::BasicType
            | StreamerElementSchemaKind::String
            | StreamerElementSchemaKind::Object
            | StreamerElementSchemaKind::ObjectAny
            | StreamerElementSchemaKind::Stl { .. } => {}
        }

        let Some(field) = object.fields().get(*field_index) else {
            return Err(dynamic_object_schema_error(
                object,
                format!(
                    "field count does not match registered schema for `{}`",
                    schema.class_name()
                ),
            ));
        };

        if field.name() != element.name() {
            return Err(dynamic_object_schema_error(
                object,
                format!(
                    "field `{}` does not match registered schema field `{}`",
                    field.name(),
                    element.name()
                ),
            ));
        }

        match element.kind() {
            StreamerElementSchemaKind::BasicType => {
                validate_basic_field_against_schema(field, element, object)?
            }
            StreamerElementSchemaKind::String => {
                if !matches!(field.value(), DynamicValue::String(_)) {
                    return Err(dynamic_object_schema_error(
                        object,
                        format!(
                            "field `{}` is not compatible with registered string schema",
                            field.name()
                        ),
                    ));
                }
            }
            StreamerElementSchemaKind::Object | StreamerElementSchemaKind::ObjectAny => {
                let DynamicValue::Object(nested) = field.value() else {
                    return Err(dynamic_object_schema_error(
                        object,
                        format!(
                            "field `{}` is not compatible with registered object schema",
                            field.name()
                        ),
                    ));
                };

                let Some(nested_schema) = registry.get_latest(nested.class_name()) else {
                    return Err(dynamic_object_schema_error(
                        object,
                        format!(
                            "field `{}` refers to nested class `{}` without a registered schema",
                            field.name(),
                            nested.class_name()
                        ),
                    ));
                };
                validate_dynamic_object_against_schema(nested, nested_schema, registry)?;
            }
            StreamerElementSchemaKind::Stl { stl_type, c_type } => {
                validate_stl_field_against_schema(field, *stl_type, *c_type, element, object)?
            }
            StreamerElementSchemaKind::Base { .. }
            | StreamerElementSchemaKind::BasicPointer { .. }
            | StreamerElementSchemaKind::ObjectPointer => unreachable!(),
        }

        *field_index += 1;
    }

    Ok(())
}

fn validate_tobject_field(object: &DynamicObject, field: &DynamicField, name: &str) -> Result<()> {
    if matches!(field.value(), DynamicValue::UInt32(_)) {
        Ok(())
    } else {
        Err(dynamic_object_schema_error(
            object,
            format!("field `{name}` does not match registered TObject schema"),
        ))
    }
}

fn validate_basic_field_against_schema(
    field: &DynamicField,
    element: &StreamerElementSchema,
    object: &DynamicObject,
) -> Result<()> {
    let array_len = element
        .max_index()
        .first()
        .copied()
        .unwrap_or(0)
        .max(element.array_length());
    let is_array = element.array_dim() > 0 || array_len > 0;

    if is_array {
        let DynamicValue::Array(values) = field.value() else {
            return Err(dynamic_object_schema_error(
                object,
                format!(
                    "field `{}` is not compatible with registered array schema",
                    field.name()
                ),
            ));
        };
        if usize::try_from(array_len).unwrap_or(usize::MAX) != values.len() {
            return Err(dynamic_object_schema_error(
                object,
                format!(
                    "field `{}` length does not match registered array schema",
                    field.name()
                ),
            ));
        }
        for value in values {
            if !dynamic_value_matches_primitive_type(value, element.type_name()) {
                return Err(dynamic_object_schema_error(
                    object,
                    format!(
                        "field `{}` element type does not match registered schema type `{}`",
                        field.name(),
                        element.type_name()
                    ),
                ));
            }
        }
        return Ok(());
    }

    if dynamic_value_matches_primitive_type(field.value(), element.type_name()) {
        Ok(())
    } else {
        Err(dynamic_object_schema_error(
            object,
            format!(
                "field `{}` does not match registered schema type `{}`",
                field.name(),
                element.type_name()
            ),
        ))
    }
}

fn validate_stl_field_against_schema(
    field: &DynamicField,
    stl_type: i32,
    c_type: i32,
    element: &StreamerElementSchema,
    object: &DynamicObject,
) -> Result<()> {
    match stl_type {
        1 => validate_stl_vector_field_against_schema(field, c_type, element, object),
        4 => validate_stl_map_field_against_schema(field, c_type, element, object),
        _ => Err(dynamic_object_schema_error(
            object,
            format!(
                "field `{}` is not compatible with registered STL schema type",
                field.name()
            ),
        )),
    }
}

fn validate_stl_vector_field_against_schema(
    field: &DynamicField,
    c_type: i32,
    element: &StreamerElementSchema,
    object: &DynamicObject,
) -> Result<()> {
    let DynamicValue::Vector(values) = field.value() else {
        return Err(dynamic_object_schema_error(
            object,
            format!(
                "field `{}` is not compatible with registered STL schema",
                field.name()
            ),
        ));
    };
    if c_type == 61 {
        let Some(schema) = parse_container_schema(element.type_name()) else {
            return Err(dynamic_object_schema_error(
                object,
                format!(
                    "field `{}` has unsupported registered STL object schema type `{}`",
                    field.name(),
                    element.type_name()
                ),
            ));
        };
        let Some(ContainerItemSchema::Object(item_class_name)) = schema.vector_item() else {
            return Err(dynamic_object_schema_error(
                object,
                format!(
                    "field `{}` has unsupported registered STL object schema type `{}`",
                    field.name(),
                    element.type_name()
                ),
            ));
        };
        for value in values {
            let DynamicValue::Object(nested) = value else {
                return Err(dynamic_object_schema_error(
                    object,
                    format!(
                        "field `{}` element type does not match registered STL object schema type `{}`",
                        field.name(),
                        element.type_name()
                    ),
                ));
            };
            if nested.class_name() != *item_class_name {
                return Err(dynamic_object_schema_error(
                    object,
                    format!(
                        "field `{}` element class `{}` does not match registered STL object schema `{}`",
                        field.name(),
                        nested.class_name(),
                        item_class_name
                    ),
                ));
            }
        }
        return Ok(());
    }
    for value in values {
        if !dynamic_value_matches_stl_item_type(value, c_type) {
            return Err(dynamic_object_schema_error(
                object,
                format!(
                    "field `{}` element type does not match registered STL schema type `{}`",
                    field.name(),
                    element.type_name()
                ),
            ));
        }
    }
    Ok(())
}

fn validate_stl_map_field_against_schema(
    field: &DynamicField,
    c_type: i32,
    element: &StreamerElementSchema,
    object: &DynamicObject,
) -> Result<()> {
    if c_type != 61 {
        return Err(dynamic_object_schema_error(
            object,
            format!(
                "field `{}` is not compatible with registered STL map schema type",
                field.name()
            ),
        ));
    }
    let DynamicValue::Map(values) = field.value() else {
        return Err(dynamic_object_schema_error(
            object,
            format!(
                "field `{}` is not compatible with registered STL map schema",
                field.name()
            ),
        ));
    };
    let Some(schema) = parse_container_schema(element.type_name()) else {
        return Err(dynamic_object_schema_error(
            object,
            format!(
                "field `{}` has unsupported registered STL map schema type `{}`",
                field.name(),
                element.type_name()
            ),
        ));
    };
    let Some((key, item_value)) = schema.map_items() else {
        return Err(dynamic_object_schema_error(
            object,
            format!(
                "field `{}` has unsupported registered STL map schema type `{}`",
                field.name(),
                element.type_name()
            ),
        ));
    };
    for (entry_key, entry_value) in values {
        if !dynamic_value_matches_container_item(entry_key, key) {
            return Err(dynamic_object_schema_error(
                object,
                format!(
                    "field `{}` key type does not match registered STL map schema `{}`",
                    field.name(),
                    element.type_name()
                ),
            ));
        }
        if !dynamic_value_matches_container_item(entry_value, item_value) {
            return Err(dynamic_object_schema_error(
                object,
                format!(
                    "field `{}` value type does not match registered STL map schema `{}`",
                    field.name(),
                    element.type_name()
                ),
            ));
        }
    }
    Ok(())
}

fn dynamic_value_matches_primitive_type(value: &DynamicValue, type_name: &str) -> bool {
    matches!(
        (value, type_name),
        (DynamicValue::Bool(_), "Bool_t" | "bool")
            | (DynamicValue::Int8(_), "Char_t" | "char")
            | (DynamicValue::UInt8(_), "UChar_t" | "unsigned char")
            | (DynamicValue::Int16(_), "Short_t" | "short")
            | (DynamicValue::UInt16(_), "UShort_t" | "unsigned short")
            | (DynamicValue::Int32(_), "Int_t" | "int")
            | (DynamicValue::UInt32(_), "UInt_t" | "unsigned int")
            | (DynamicValue::Int64(_), "Long64_t" | "long long")
            | (DynamicValue::UInt64(_), "ULong64_t" | "unsigned long long")
            | (DynamicValue::Float32(_), "Float_t" | "float")
            | (DynamicValue::Float64(_), "Double_t" | "double")
    )
}

fn dynamic_value_matches_stl_item_type(value: &DynamicValue, c_type: i32) -> bool {
    matches!(
        (value, c_type),
        (DynamicValue::Object(_), 61)
            | (DynamicValue::String(_), 65)
            | (DynamicValue::Bool(_), 18)
            | (DynamicValue::Int8(_), 1)
            | (DynamicValue::UInt8(_), 11)
            | (DynamicValue::Int16(_), 2)
            | (DynamicValue::UInt16(_), 12)
            | (DynamicValue::Int32(_), 3)
            | (DynamicValue::UInt32(_), 13)
            | (DynamicValue::Int64(_), 16)
            | (DynamicValue::UInt64(_), 17)
            | (DynamicValue::Float32(_), 5)
            | (DynamicValue::Float64(_), 8)
    )
}

fn dynamic_value_matches_named_stl_item_type(value: &DynamicValue, type_name: &str) -> bool {
    dynamic_value_matches_primitive_type(value, type_name)
        || matches!((value, type_name), (DynamicValue::String(_), "TString"))
}

fn dynamic_value_matches_container_item(
    value: &DynamicValue,
    item: &ContainerItemSchema<'_>,
) -> bool {
    match item {
        ContainerItemSchema::Primitive(primitive) => {
            dynamic_value_matches_named_stl_item_type(value, primitive.type_name())
        }
        ContainerItemSchema::String => dynamic_value_matches_named_stl_item_type(value, "TString"),
        ContainerItemSchema::Object(class_name) => matches!(
            value,
            DynamicValue::Object(object) if object.class_name() == *class_name
        ),
        ContainerItemSchema::Container(collection) => collection.codec().matches_dynamic_value(
            value,
            collection.args(),
            &mut dynamic_value_matches_container_item,
        ),
    }
}

fn dynamic_object_schema_error(object: &DynamicObject, message: String) -> Error {
    Error::Unsupported {
        kind: UnsupportedKind::BranchShape {
            description: message,
        },
        context: Box::new(
            ErrorContext::default()
                .with_class_name(object.class_name().to_owned())
                .with_object_path(object.name().to_owned()),
        ),
    }
}
