use super::tree::{
    ClonesBranchWriteContext, dynamic_object_matches_shape, validate_object_branch_shape,
};
use super::*;

pub(super) fn serialize_top_level_object(
    object: &PendingWritableObject,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
    user_keyed_encoders: &[Rc<dyn RootKeyedObjectEncoder>],
) -> Result<Vec<u8>> {
    let context = ValueWriteContext {
        streamers: user_streamers,
        encoders: user_encoders,
        keyed_encoders: user_keyed_encoders,
    };
    object.encode_keyed_payload(&context)
}

fn serialize_collection_object_top_level(object: &CollectionObject) -> Result<Vec<u8>> {
    match object {
        CollectionObject::ObjString(string) => Ok(serialize_obj_string_object(string)),
        CollectionObject::ObjArray(array) => serialize_obj_array_object(array),
        CollectionObject::List(list) => serialize_list_object(list),
        CollectionObject::Map(map) => serialize_map_object(map),
    }
}

fn serialize_collection_object_any(object: &CollectionObject) -> Result<Vec<u8>> {
    Ok(crate::rootio::write::wrap_object_any_new_class(
        object.class_name(),
        serialize_collection_object_top_level(object)?.as_slice(),
    ))
}

fn serialize_obj_string_object(object: &crate::value::ObjStringObject) -> Vec<u8> {
    let mut body = Vec::new();
    write_i16(&mut body, 1);
    write_u32(&mut body, 0);
    write_u32(&mut body, 0);
    append_tstring(&mut body, object.value().as_bytes());
    frame_bytes(1, &body)
}

fn serialize_obj_array_object(object: &crate::value::ObjArrayObject) -> Result<Vec<u8>> {
    let objects = object
        .items()
        .iter()
        .map(|item| match item {
            Some(item) => serialize_collection_object_any(item),
            None => {
                let mut bytes = Vec::new();
                write_u32(&mut bytes, 0);
                Ok(bytes)
            }
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(encode_framed_object(
        &crate::rootio::classes::common::TObjArrayV3 {
            bits: 0,
            name: object.name().to_owned(),
            lower_bound: 0,
            objects,
        },
    ))
}

fn serialize_list_object(object: &crate::value::ListObject) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    write_i16(&mut body, 5);
    write_u32(&mut body, 0);
    write_u32(&mut body, 0);
    append_tstring(&mut body, object.name().as_bytes());
    write_i32(&mut body, i32::try_from(object.len()).unwrap_or(i32::MAX));
    for item in object.items() {
        body.extend_from_slice(&serialize_collection_object_any(item)?);
        body.push(0);
    }
    Ok(frame_bytes(5, &body))
}

fn serialize_map_object(object: &crate::value::MapObject) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    write_i16(&mut body, 3);
    write_u32(&mut body, 0);
    write_u32(&mut body, 0);
    append_tstring(&mut body, object.name().as_bytes());
    write_i32(&mut body, i32::try_from(object.len()).unwrap_or(i32::MAX));
    for (key, value) in object.iter() {
        body.extend_from_slice(&serialize_collection_object_any(key)?);
        body.extend_from_slice(&serialize_collection_object_any(value)?);
    }
    Ok(frame_bytes(3, &body))
}

impl RootValueCodec for DynamicObject {
    fn encode_value_payload(&self, context: &ValueWriteContext<'_>) -> Result<Vec<u8>> {
        serialize_dynamic_value_payload(self, context.streamers, context.encoders)
    }
}

impl BranchValueCodec for DynamicObject {
    fn encode_branch_payload(&self, context: &BranchValueWriteContext<'_>) -> Result<Vec<u8>> {
        serialize_dynamic_branch_value_payload(self, context)
    }

    fn matches_branch_shape(&self, prototype: &Self) -> bool {
        dynamic_object_matches_shape(self, prototype)
    }
}

impl RootValueCodec for CollectionObject {
    fn encode_value_payload(&self, _context: &ValueWriteContext<'_>) -> Result<Vec<u8>> {
        serialize_collection_object_top_level(self)
    }
}

fn serialize_dynamic_object(
    object: &DynamicObject,
    user_streamers: &StreamerRegistry,
) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    serialize_dynamic_object_fields(object, &mut body, user_streamers)?;
    let version = user_streamers
        .get_latest(object.class_name())
        .map(|schema| schema.version())
        .unwrap_or(1);
    Ok(frame_bytes(
        i16::try_from(version).unwrap_or(i16::MAX),
        &body,
    ))
}

fn serialize_dynamic_value_payload(
    object: &DynamicObject,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
) -> Result<Vec<u8>> {
    let encoders: Vec<_> = user_encoders
        .iter()
        .filter(|encoder| encoder.class_name() == object.class_name())
        .collect();
    if encoders.is_empty() {
        return serialize_dynamic_object(object, user_streamers);
    }

    let version = user_streamers
        .get_latest(object.class_name())
        .map(|schema| schema.version())
        .ok_or_else(|| Error::Unsupported {
            kind: UnsupportedKind::CustomEncoderMissingStreamer {
                class_name: object.class_name().to_owned(),
            },
            context: Box::new(
                ErrorContext::default()
                    .with_class_name(object.class_name().to_owned())
                    .with_object_path(object.name().to_owned()),
            ),
        })?;
    let version = i16::try_from(version).unwrap_or(i16::MAX);
    let matching: Vec<_> = encoders
        .into_iter()
        .filter(|encoder| encoder.class_version() == version)
        .collect();
    let encoder = if matching.len() > 1 {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::DuplicateCustomEncoder {
                class_name: object.class_name().to_owned(),
                version,
            },
            context: Box::new(
                ErrorContext::default()
                    .with_class_name(object.class_name().to_owned())
                    .with_class_version(version)
                    .with_object_path(object.name().to_owned()),
            ),
        });
    } else if let Some(encoder) = matching.into_iter().next() {
        encoder
    } else {
        let mut available_versions: Vec<_> = user_encoders
            .iter()
            .filter(|encoder| encoder.class_name() == object.class_name())
            .map(|encoder| encoder.class_version())
            .collect();
        available_versions.sort_unstable();
        available_versions.dedup();
        return Err(Error::Unsupported {
            kind: UnsupportedKind::CustomEncoderVersionMissing {
                class_name: object.class_name().to_owned(),
                version,
                available_versions,
            },
            context: Box::new(
                ErrorContext::default()
                    .with_class_name(object.class_name().to_owned())
                    .with_class_version(version)
                    .with_object_path(object.name().to_owned()),
            ),
        });
    };
    encoder.encode_object(object)
}

pub(super) fn serialize_dynamic_object_branch_entries(
    objects: &[DynamicObject],
    key_len: u16,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
    path: &Path,
    tree_name: &str,
    branch_name: &str,
) -> Result<(Vec<u8>, usize)> {
    let mut payload = Vec::new();
    let mut offsets = Vec::with_capacity(objects.len().saturating_add(1));
    let key_len = u32::from(key_len);

    for object in objects {
        offsets.push(key_len.saturating_add(u32::try_from(payload.len()).unwrap_or(u32::MAX)));
        payload.extend_from_slice(&serialize_dynamic_branch_object_body(
            object,
            user_streamers,
            user_encoders,
            path,
            tree_name,
            branch_name,
        )?);
    }
    let data_len = payload.len();
    offsets.push(0);

    write_u32(
        &mut payload,
        u32::try_from(offsets.len()).unwrap_or(u32::MAX),
    );
    for offset in offsets {
        write_u32(&mut payload, offset);
    }

    Ok((payload, data_len))
}

pub(super) fn serialize_string_branch_entries(
    entries: &[Vec<u8>],
    key_len: u16,
) -> (Vec<u8>, usize) {
    let mut payload = Vec::new();
    let mut offsets = Vec::with_capacity(entries.len().saturating_add(1));
    let key_len = u32::from(key_len);

    for entry in entries {
        offsets.push(key_len.saturating_add(u32::try_from(payload.len()).unwrap_or(u32::MAX)));
        append_tstring(&mut payload, entry);
    }
    let data_len = payload.len();
    offsets.push(key_len.saturating_add(u32::try_from(data_len).unwrap_or(u32::MAX)));

    write_u32(
        &mut payload,
        u32::try_from(offsets.len()).unwrap_or(u32::MAX),
    );
    for offset in offsets {
        write_u32(&mut payload, offset);
    }

    (payload, data_len)
}

pub(super) fn serialize_jagged_primitive_branch_entries(
    entries: &[Vec<u8>],
    key_len: u16,
) -> (Vec<u8>, usize) {
    let mut payload = Vec::new();
    let mut offsets = Vec::with_capacity(entries.len().saturating_add(1));
    let key_len = u32::from(key_len);

    for entry in entries {
        offsets.push(key_len.saturating_add(u32::try_from(payload.len()).unwrap_or(u32::MAX)));
        payload.extend_from_slice(entry);
    }
    let data_len = payload.len();
    offsets.push(0);

    write_u32(
        &mut payload,
        u32::try_from(offsets.len()).unwrap_or(u32::MAX),
    );
    for offset in offsets {
        write_u32(&mut payload, offset);
    }

    (payload, data_len)
}

pub(super) fn serialize_dynamic_clones_branch_entries(
    prototype: &DynamicObject,
    entries: &[Vec<DynamicObject>],
    key_len: u16,
    context: &ClonesBranchWriteContext<'_>,
) -> Result<(Vec<u8>, usize)> {
    let mut payload = Vec::new();
    let mut offsets = Vec::with_capacity(entries.len().saturating_add(1));
    let key_len = u32::from(key_len);

    for entry in entries {
        offsets.push(key_len.saturating_add(u32::try_from(payload.len()).unwrap_or(u32::MAX)));
        payload.extend_from_slice(&serialize_dynamic_clones_array(
            prototype,
            entry.as_slice(),
            context,
        )?);
    }
    let data_len = payload.len();
    offsets.push(key_len.saturating_add(u32::try_from(data_len).unwrap_or(u32::MAX)));

    write_u32(
        &mut payload,
        u32::try_from(offsets.len()).unwrap_or(u32::MAX),
    );
    for offset in offsets {
        write_u32(&mut payload, offset);
    }

    Ok((payload, data_len))
}

pub(super) fn serialize_dynamic_branch_object_body(
    object: &DynamicObject,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
    path: &Path,
    tree_name: &str,
    branch_name: &str,
) -> Result<Vec<u8>> {
    let context = BranchValueWriteContext {
        path,
        tree_name,
        branch_name,
        streamers: user_streamers,
        encoders: user_encoders,
    };
    object.encode_branch_payload(&context)
}

fn serialize_dynamic_branch_value_payload(
    object: &DynamicObject,
    context: &BranchValueWriteContext<'_>,
) -> Result<Vec<u8>> {
    if let Some(payload) = maybe_encode_custom_branch_object(
        object,
        context.streamers,
        context.encoders,
        context.path,
        context.tree_name,
        context.branch_name,
    )? {
        return Ok(payload);
    }

    if let Some(schema) = context.streamers.get_latest(object.class_name()) {
        let mut body = Vec::new();
        serialize_dynamic_object_schema_body(object, schema, &mut body, context.streamers)?;
        Ok(body)
    } else {
        let mut body = Vec::new();
        serialize_dynamic_object_fields(object, &mut body, context.streamers)?;
        Ok(body)
    }
}

fn serialize_dynamic_object_fields(
    object: &DynamicObject,
    buffer: &mut Vec<u8>,
    user_streamers: &StreamerRegistry,
) -> Result<()> {
    for field in object.fields() {
        match field.value() {
            DynamicValue::Vector(_) => {
                serialize_dynamic_stl_value(field.value(), buffer, user_streamers)?
            }
            _ => serialize_dynamic_value(field.value(), buffer, user_streamers)?,
        }
    }
    Ok(())
}

fn maybe_encode_custom_branch_object(
    object: &DynamicObject,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
    path: &Path,
    tree_name: &str,
    branch_name: &str,
) -> Result<Option<Vec<u8>>> {
    let encoders: Vec<_> = user_encoders
        .iter()
        .filter(|encoder| encoder.class_name() == object.class_name())
        .collect();
    if encoders.is_empty() {
        return Ok(None);
    }

    let version = user_streamers
        .get_latest(object.class_name())
        .map(|schema| schema.version())
        .ok_or_else(|| Error::Unsupported {
            kind: UnsupportedKind::CustomEncoderMissingStreamer {
                class_name: object.class_name().to_owned(),
            },
            context: Box::new(
                branch_context(path, tree_name, branch_name)
                    .with_class_name(object.class_name().to_owned()),
            ),
        })?;
    let version = i16::try_from(version).unwrap_or(i16::MAX);
    let matching: Vec<_> = encoders
        .into_iter()
        .filter(|encoder| encoder.class_version() == version)
        .collect();
    let encoder = if matching.len() > 1 {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::DuplicateCustomEncoder {
                class_name: object.class_name().to_owned(),
                version,
            },
            context: Box::new(
                branch_context(path, tree_name, branch_name)
                    .with_class_name(object.class_name().to_owned())
                    .with_class_version(version),
            ),
        });
    } else if let Some(encoder) = matching.into_iter().next() {
        encoder
    } else {
        let mut available_versions: Vec<_> = user_encoders
            .iter()
            .filter(|encoder| encoder.class_name() == object.class_name())
            .map(|encoder| encoder.class_version())
            .collect();
        available_versions.sort_unstable();
        available_versions.dedup();
        return Err(Error::Unsupported {
            kind: UnsupportedKind::CustomEncoderVersionMissing {
                class_name: object.class_name().to_owned(),
                version,
                available_versions,
            },
            context: Box::new(
                branch_context(path, tree_name, branch_name)
                    .with_class_name(object.class_name().to_owned())
                    .with_class_version(version),
            ),
        });
    };

    encoder.encode_object(object).map(Some)
}

pub(super) fn serialize_dynamic_clones_array(
    prototype: &DynamicObject,
    items: &[DynamicObject],
    context: &ClonesBranchWriteContext<'_>,
) -> Result<Vec<u8>> {
    for item in items {
        validate_object_branch_shape(item, prototype, Path::new(""), "", prototype.name())?;
    }

    let element_version = context
        .basket
        .user_streamers
        .get_latest(prototype.class_name())
        .map(|schema| schema.version())
        .unwrap_or(1);
    let declared = format!("{};{}", prototype.class_name(), element_version);

    let mut body = Vec::new();
    write_u16(&mut body, 1);
    write_u32(&mut body, 0);
    write_u32(&mut body, 0x0000_1000);
    append_tstring(&mut body, prototype.name().as_bytes());
    append_tstring(&mut body, declared.as_bytes());
    write_i32(&mut body, i32::try_from(items.len()).unwrap_or(i32::MAX));
    write_i32(&mut body, 0);

    let uses_custom_encoder = context
        .basket
        .user_encoders
        .iter()
        .any(|encoder| encoder.class_name() == prototype.class_name());
    if uses_custom_encoder {
        let branch_context = BranchValueWriteContext {
            path: context.basket.path,
            tree_name: context.basket.tree_name,
            branch_name: context.branch_name,
            streamers: context.basket.user_streamers,
            encoders: context.basket.user_encoders,
        };
        for item in items {
            let payload = item.encode_branch_payload(&branch_context)?;
            body.extend_from_slice(&frame_bytes(
                i16::try_from(element_version).unwrap_or(i16::MAX),
                &payload,
            ));
        }
    } else if let Some(schema) = context
        .basket
        .user_streamers
        .get_exact(prototype.class_name(), element_version)
        .or_else(|| {
            context
                .basket
                .user_streamers
                .get_latest(prototype.class_name())
        })
    {
        serialize_memberwise_dynamic_objects(
            schema,
            items,
            &mut body,
            context.basket.user_streamers,
        )?;
    } else {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing TClonesArray branches without registered streamers",
            },
            context: Box::new(
                ErrorContext::default()
                    .with_class_name(prototype.class_name().to_owned())
                    .with_object_path(prototype.name().to_owned()),
            ),
        });
    }

    Ok(frame_bytes(4, &body))
}

fn serialize_dynamic_object_schema_body(
    object: &DynamicObject,
    schema: &crate::rootio::streamer::StreamerSchema,
    buffer: &mut Vec<u8>,
    user_streamers: &StreamerRegistry,
) -> Result<()> {
    for element in schema.elements() {
        match element.kind() {
            crate::rootio::streamer::StreamerElementSchemaKind::Base { base_version: _ }
                if element.name() == "TObject" =>
            {
                let unique_id = object
                    .field("fUniqueID")
                    .map_or(Ok(0_u32), |field| match field.value() {
                        DynamicValue::UInt32(value) => Ok(*value),
                        _ => Err(Error::SchemaMismatch {
                            expected: ExpectedType::Description("u32".to_owned()),
                            found: FoundType::Description("non-u32 TObject field".to_owned()),
                            context: Box::new(
                                ErrorContext::default()
                                    .with_class_name(object.class_name().to_owned())
                                    .with_branch_path("fUniqueID".to_owned()),
                            ),
                        }),
                    })?;
                let bits =
                    object
                        .field("fBits")
                        .map_or(Ok(0_u32), |field| match field.value() {
                            DynamicValue::UInt32(value) => Ok(*value),
                            _ => Err(Error::SchemaMismatch {
                                expected: ExpectedType::Description("u32".to_owned()),
                                found: FoundType::Description("non-u32 TObject field".to_owned()),
                                context: Box::new(
                                    ErrorContext::default()
                                        .with_class_name(object.class_name().to_owned())
                                        .with_branch_path("fBits".to_owned()),
                                ),
                            }),
                        })?;
                write_u16(buffer, 1);
                write_u32(buffer, unique_id);
                write_u32(buffer, bits);
            }
            crate::rootio::streamer::StreamerElementSchemaKind::Base { base_version } => {
                let base = user_streamers
                    .get_exact(element.name(), *base_version)
                    .ok_or_else(|| Error::Unsupported {
                        kind: UnsupportedKind::RootClassVersion {
                            class_name: element.name().to_owned(),
                            version: i16::try_from(*base_version).unwrap_or(i16::MAX),
                        },
                        context: Box::new(
                            ErrorContext::default()
                                .with_class_name(object.class_name().to_owned())
                                .with_branch_path(element.name().to_owned()),
                        ),
                    })?;
                serialize_dynamic_object_schema_body(object, base, buffer, user_streamers)?;
            }
            crate::rootio::streamer::StreamerElementSchemaKind::BasicType
            | crate::rootio::streamer::StreamerElementSchemaKind::String
            | crate::rootio::streamer::StreamerElementSchemaKind::Object
            | crate::rootio::streamer::StreamerElementSchemaKind::ObjectAny => {
                let field = object
                    .field(element.name())
                    .ok_or_else(|| Error::MissingPath {
                        path: element.name().to_owned(),
                        context: Box::new(
                            ErrorContext::default()
                                .with_class_name(object.class_name().to_owned())
                                .with_branch_path(element.name().to_owned()),
                        ),
                    })?;
                serialize_dynamic_value(field.value(), buffer, user_streamers)?;
            }
            crate::rootio::streamer::StreamerElementSchemaKind::Stl { stl_type, .. } => {
                if *stl_type != 1 {
                    return Err(Error::Unsupported {
                        kind: UnsupportedKind::Feature {
                            name: "writing unsupported STL schema elements",
                        },
                        context: Box::new(
                            ErrorContext::default()
                                .with_class_name(object.class_name().to_owned())
                                .with_branch_path(element.name().to_owned()),
                        ),
                    });
                }
                let field = object
                    .field(element.name())
                    .ok_or_else(|| Error::MissingPath {
                        path: element.name().to_owned(),
                        context: Box::new(
                            ErrorContext::default()
                                .with_class_name(object.class_name().to_owned())
                                .with_branch_path(element.name().to_owned()),
                        ),
                    })?;
                serialize_dynamic_stl_value(field.value(), buffer, user_streamers)?;
            }
            crate::rootio::streamer::StreamerElementSchemaKind::BasicPointer { .. }
            | crate::rootio::streamer::StreamerElementSchemaKind::ObjectPointer => {
                return Err(Error::Unsupported {
                    kind: UnsupportedKind::Feature {
                        name: "writing unsupported object-branch schema elements",
                    },
                    context: Box::new(
                        ErrorContext::default()
                            .with_class_name(object.class_name().to_owned())
                            .with_branch_path(element.name().to_owned()),
                    ),
                });
            }
        }
    }
    Ok(())
}

fn serialize_memberwise_dynamic_objects(
    schema: &crate::rootio::streamer::StreamerSchema,
    objects: &[DynamicObject],
    buffer: &mut Vec<u8>,
    user_streamers: &StreamerRegistry,
) -> Result<()> {
    use crate::rootio::streamer::StreamerElementSchemaKind;

    for element in schema.elements() {
        match element.kind() {
            StreamerElementSchemaKind::BasicType | StreamerElementSchemaKind::String => {
                for object in objects {
                    let field = object
                        .field(element.name())
                        .ok_or_else(|| Error::MissingPath {
                            path: element.name().to_owned(),
                            context: Box::new(
                                ErrorContext::default()
                                    .with_class_name(object.class_name().to_owned())
                                    .with_branch_path(element.name().to_owned()),
                            ),
                        })?;
                    serialize_dynamic_value(field.value(), buffer, user_streamers)?;
                }
            }
            StreamerElementSchemaKind::Base { base_version } if element.name() == "TObject" => {
                for object in objects {
                    let unique_id = object
                        .field("fUniqueID")
                        .and_then(|field| match field.value() {
                            DynamicValue::UInt32(value) => Some(*value),
                            _ => None,
                        })
                        .unwrap_or(0);
                    let bits = object
                        .field("fBits")
                        .and_then(|field| match field.value() {
                            DynamicValue::UInt32(value) => Some(*value),
                            _ => None,
                        })
                        .unwrap_or(0);
                    write_u16(buffer, 1);
                    write_u32(buffer, unique_id);
                    write_u32(buffer, bits);
                }
            }
            StreamerElementSchemaKind::Base { base_version } => {
                let base_schema = user_streamers
                    .get_exact(element.name(), *base_version)
                    .ok_or_else(|| Error::Unsupported {
                        kind: UnsupportedKind::RootClassVersion {
                            class_name: element.name().to_owned(),
                            version: i16::try_from(*base_version).unwrap_or(i16::MAX),
                        },
                        context: Box::new(
                            ErrorContext::default().with_class_name(element.name().to_owned()),
                        ),
                    })?;
                serialize_memberwise_dynamic_objects(base_schema, objects, buffer, user_streamers)?;
            }
            StreamerElementSchemaKind::Object | StreamerElementSchemaKind::ObjectAny => {
                let mut nested = Vec::with_capacity(objects.len());
                for object in objects {
                    let field = object
                        .field(element.name())
                        .ok_or_else(|| Error::MissingPath {
                            path: element.name().to_owned(),
                            context: Box::new(
                                ErrorContext::default()
                                    .with_class_name(object.class_name().to_owned())
                                    .with_branch_path(element.name().to_owned()),
                            ),
                        })?;
                    let DynamicValue::Object(value) = field.value() else {
                        return Err(Error::SchemaMismatch {
                            expected: ExpectedType::Description("nested ROOT object".to_owned()),
                            found: FoundType::Description("non-object field".to_owned()),
                            context: Box::new(
                                ErrorContext::default()
                                    .with_class_name(object.class_name().to_owned())
                                    .with_branch_path(element.name().to_owned()),
                            ),
                        });
                    };
                    nested.push((**value).clone());
                }
                let nested_class = element.type_name().trim().trim_end_matches('*').trim();
                let nested_schema =
                    user_streamers
                        .get_latest(nested_class)
                        .ok_or_else(|| Error::Unsupported {
                            kind: UnsupportedKind::RootClass {
                                class_name: nested_class.to_owned(),
                            },
                            context: Box::new(
                                ErrorContext::default()
                                    .with_class_name(nested_class.to_owned())
                                    .with_branch_path(element.name().to_owned()),
                            ),
                        })?;
                serialize_memberwise_dynamic_objects(
                    nested_schema,
                    nested.as_slice(),
                    buffer,
                    user_streamers,
                )?;
            }
            StreamerElementSchemaKind::BasicPointer { .. }
            | StreamerElementSchemaKind::ObjectPointer
            | StreamerElementSchemaKind::Stl { .. } => {
                return Err(Error::Unsupported {
                    kind: UnsupportedKind::Feature {
                        name: "writing unsupported memberwise clones schema elements",
                    },
                    context: Box::new(
                        ErrorContext::default()
                            .with_class_name(schema.class_name().to_owned())
                            .with_branch_path(element.name().to_owned()),
                    ),
                });
            }
        }
    }

    Ok(())
}

fn serialize_dynamic_value(
    value: &DynamicValue,
    buffer: &mut Vec<u8>,
    user_streamers: &StreamerRegistry,
) -> Result<()> {
    match value {
        DynamicValue::Bool(value) => buffer.push(u8::from(*value)),
        DynamicValue::Int8(value) => buffer.push(*value as u8),
        DynamicValue::UInt8(value) => buffer.push(*value),
        DynamicValue::Int16(value) => write_i16(buffer, *value),
        DynamicValue::UInt16(value) => write_u16(buffer, *value),
        DynamicValue::Int32(value) => write_i32(buffer, *value),
        DynamicValue::UInt32(value) => write_u32(buffer, *value),
        DynamicValue::Int64(value) => write_i64(buffer, *value),
        DynamicValue::UInt64(value) => write_u64(buffer, *value),
        DynamicValue::Float32(value) => write_f32(buffer, *value),
        DynamicValue::Float64(value) => write_f64(buffer, *value),
        DynamicValue::String(value) => append_tstring(buffer, value.as_bytes()),
        DynamicValue::Object(object) => {
            buffer.extend_from_slice(&serialize_dynamic_object(object, user_streamers)?)
        }
        DynamicValue::Array(values) => {
            if values.is_empty() {
                return Err(Error::Unsupported {
                    kind: UnsupportedKind::Feature {
                        name: "writing empty dynamic arrays",
                    },
                    context: Box::new(file_context(Path::new(""))),
                });
            }
            for value in values {
                match value {
                    DynamicValue::Array(_)
                    | DynamicValue::Vector(_)
                    | DynamicValue::Map(_)
                    | DynamicValue::String(_)
                    | DynamicValue::Object(_) => {
                        return Err(Error::Unsupported {
                            kind: UnsupportedKind::Feature {
                                name: "writing non-primitive dynamic arrays",
                            },
                            context: Box::new(file_context(Path::new(""))),
                        });
                    }
                    _ => serialize_dynamic_value(value, buffer, user_streamers)?,
                }
            }
        }
        DynamicValue::Vector(_) => {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "writing STL vectors outside STL schema elements",
                },
                context: Box::new(file_context(Path::new(""))),
            });
        }
        DynamicValue::Map(_) => {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "writing STL maps outside STL schema elements",
                },
                context: Box::new(file_context(Path::new(""))),
            });
        }
    }
    Ok(())
}

fn serialize_dynamic_stl_value(
    value: &DynamicValue,
    buffer: &mut Vec<u8>,
    user_streamers: &StreamerRegistry,
) -> Result<()> {
    let DynamicValue::Vector(values) = value else {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing unsupported STL schema elements",
            },
            context: Box::new(file_context(Path::new(""))),
        });
    };
    let mut body = Vec::new();
    write_i32(&mut body, i32::try_from(values.len()).unwrap_or(i32::MAX));
    for value in values {
        match value {
            DynamicValue::String(text) => append_tstring(&mut body, text.as_bytes()),
            DynamicValue::Object(object) => {
                body.extend_from_slice(&serialize_dynamic_object(object, user_streamers)?);
            }
            DynamicValue::Array(_) | DynamicValue::Vector(_) => {
                return Err(Error::Unsupported {
                    kind: UnsupportedKind::Feature {
                        name: "writing non-primitive STL vectors",
                    },
                    context: Box::new(file_context(Path::new(""))),
                });
            }
            _ => serialize_dynamic_value(value, &mut body, user_streamers)?,
        }
    }
    buffer.extend_from_slice(&frame_bytes(9, &body));
    Ok(())
}
