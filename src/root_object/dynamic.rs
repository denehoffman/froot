use crate::dynamic::{DynamicObject, DynamicValue};
use crate::error::unsupported_root_class_version;
use crate::file::FileState;
use crate::layout::{LayoutField, LayoutObject, LayoutValue};
use crate::rootio::payload::{ObjectCursor, ObjectFrame};
use crate::rootio::streamer::{
    StreamerElementSchema, StreamerElementSchemaKind, StreamerRegistry, StreamerSchema,
};
use crate::{
    Error, ErrorContext, ExpectedType, FormatErrorKind, FoundType, Result, UnsupportedKind,
};

pub(crate) fn decode_dynamic_object(
    payload: &[u8],
    class_name: &str,
    name: &str,
    title: &str,
    offset: u64,
    registry: &StreamerRegistry,
) -> Result<DynamicObject> {
    let mut cursor = DynamicCursor::new(payload, offset, class_name.to_owned());
    cursor.read_dynamic_object(class_name, name, title, registry)
}

pub(crate) fn decode_dynamic_branch_object_body(
    payload: &[u8],
    class_name: &str,
    class_version: i32,
    name: &str,
    title: &str,
    offset: u64,
    registry: &StreamerRegistry,
) -> Result<DynamicObject> {
    let mut cursor = DynamicCursor::new(payload, offset, class_name.to_owned());
    cursor.read_dynamic_branch_object_body(class_name, class_version, name, title, registry)
}

pub(crate) fn decode_dynamic_stl_value(
    payload: &[u8],
    type_name: &str,
    offset: u64,
    registry: &StreamerRegistry,
) -> Result<DynamicValue> {
    let mut cursor = DynamicCursor::new(payload, offset, type_name.to_owned());
    cursor.read_dynamic_stl_container_value(type_name, registry)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DynamicClonesArrayData {
    pub(crate) name: String,
    pub(crate) element_class_name: String,
    pub(crate) element_class_version: Option<i32>,
    pub(crate) items: Vec<LayoutObject>,
}

pub(crate) fn decode_dynamic_clones_array(
    payload: &[u8],
    offset: u64,
    registry: &StreamerRegistry,
    state: Option<&FileState>,
) -> Result<DynamicClonesArrayData> {
    let mut cursor = DynamicCursor::new(payload, offset, "TClonesArray".to_owned());
    cursor.read_dynamic_clones_array(registry, state)
}

struct DynamicCursor<'a> {
    cursor: ObjectCursor<'a>,
    object_class_name: String,
}

impl<'a> DynamicCursor<'a> {
    fn new(bytes: &'a [u8], base_offset: u64, object_class_name: String) -> Self {
        Self {
            cursor: ObjectCursor::new(bytes, base_offset),
            object_class_name,
        }
    }

    fn read_dynamic_object(
        &mut self,
        class_name: &str,
        name: &str,
        title: &str,
        registry: &StreamerRegistry,
    ) -> Result<DynamicObject> {
        let frame = self.read_frame(
            "dynamic ROOT object",
            "dynamic object byte count",
            class_name,
        )?;
        let schema = self.resolve_schema(frame, class_name, registry)?;
        let fields = self.read_schema_fields(class_name, schema, registry)?;
        self.finish_frame(frame, "dynamic ROOT object payload", class_name)?;

        Ok(LayoutObject::new(class_name, name, title, fields).into_dynamic_object())
    }

    fn read_dynamic_branch_object_body(
        &mut self,
        class_name: &str,
        class_version: i32,
        name: &str,
        title: &str,
        registry: &StreamerRegistry,
    ) -> Result<DynamicObject> {
        let schema = registry
            .get_exact(class_name, class_version)
            .ok_or_else(|| {
                unsupported_root_class_version(
                    class_name,
                    i16::try_from(class_version).unwrap_or(i16::MAX),
                    registry.versions(class_name),
                    None,
                    self.context_now(class_name)
                        .with_class_version(i16::try_from(class_version).unwrap_or(i16::MAX)),
                )
            })?;
        let fields = self.read_branch_object_schema_fields(class_name, schema, registry)?;

        Ok(LayoutObject::new(class_name, name, title, fields).into_dynamic_object())
    }

    fn read_dynamic_clones_array(
        &mut self,
        registry: &StreamerRegistry,
        state: Option<&FileState>,
    ) -> Result<DynamicClonesArrayData> {
        let frame = self.read_frame(
            "dynamic ROOT object",
            "dynamic object byte count",
            "TClonesArray",
        )?;
        if !(1..=4).contains(&frame.version) {
            return Err(unsupported_root_class_version(
                "TClonesArray",
                frame.version,
                Some(vec![1, 2, 3, 4]),
                None,
                self.context_at(frame.start_offset, "TClonesArray"),
            ));
        }

        if frame.version > 2 {
            self.read_tobject("dynamic ROOT object")?;
        }

        let name = if frame.version > 1 {
            self.read_tstring("dynamic ROOT object")?
        } else {
            String::new()
        };

        let declared = self.read_tstring("dynamic ROOT object")?;
        let (element_class_name, element_class_version) = parse_clones_array_element(&declared);

        let nobjects = self.read_i32("dynamic ROOT object")?;
        let nobjects = usize::try_from(nobjects.abs()).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "TClonesArray::nobjects",
                    value: i64::from(nobjects),
                },
                self.context_at(frame.start_offset, "TClonesArray"),
            )
        })?;
        let _lower_bound = self.read_i32("dynamic ROOT object")?;

        let mut builders = (0..nobjects)
            .map(|_| LayoutObject::named(&element_class_name, "", ""))
            .collect::<Vec<_>>();
        if clones_array_uses_objectwise_layout(self.cursor.remaining_bytes()) {
            let items = self.read_objectwise_clones_array_items(
                &element_class_name,
                element_class_version,
                nobjects,
                registry,
                state,
            )?;
            self.finish_frame(frame, "dynamic ROOT object payload", "TClonesArray")?;

            return Ok(DynamicClonesArrayData {
                name,
                element_class_name,
                element_class_version,
                items,
            });
        }

        let schema = resolve_clones_array_schema(
            registry,
            &element_class_name,
            element_class_version,
            frame.start_offset,
        )?;
        self.read_memberwise_schema_fields(&element_class_name, schema, registry, &mut builders)?;
        self.finish_frame(frame, "dynamic ROOT object payload", "TClonesArray")?;

        Ok(DynamicClonesArrayData {
            name,
            element_class_name,
            element_class_version,
            items: builders.into_iter().collect(),
        })
    }

    fn read_dynamic_stl_container_value(
        &mut self,
        type_name: &str,
        registry: &StreamerRegistry,
    ) -> Result<DynamicValue> {
        let Some(collection) = supported_stl_collection_type(type_name) else {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "dynamic object STL fields",
                },
                context: Box::new(self.context_now(type_name)),
            });
        };
        Ok(self
            .read_stl_collection_value(type_name, None, collection, registry)?
            .into_dynamic_value())
    }

    fn read_objectwise_clones_array_items(
        &mut self,
        element_class_name: &str,
        element_class_version: Option<i32>,
        nobjects: usize,
        registry: &StreamerRegistry,
        state: Option<&FileState>,
    ) -> Result<Vec<LayoutObject>> {
        let mut items = Vec::with_capacity(nobjects);
        for _ in 0..nobjects {
            if self.cursor.remaining_bytes().first().copied() == Some(1) {
                self.cursor.skip(
                    1,
                    "dynamic ROOT object",
                    self.context_now(&self.object_class_name),
                )?;
            }

            let item_start = self.cursor.position();
            match self.read_dynamic_object(element_class_name, "", "", registry) {
                Ok(item) => items.push(LayoutObject::from_dynamic_object(item)),
                Err(error) => {
                    let Some(state) = state else {
                        return Err(error);
                    };
                    self.cursor.set_position(item_start);
                    let payload_offset = self.cursor.offset();
                    let frame = self.read_frame(
                        "dynamic ROOT object",
                        "dynamic object byte count",
                        element_class_name,
                    )?;
                    let payload_start = self.cursor.position();
                    self.cursor.set_position(payload_start);
                    let payload = self.cursor.read_bytes(
                        frame.end - payload_start,
                        "dynamic ROOT object",
                        self.context_now(element_class_name),
                    )?;
                    let decoder = resolve_clones_array_decoder(
                        state,
                        registry,
                        element_class_name,
                        element_class_version,
                        payload_offset,
                    )?;
                    let item = decoder.decode_object(payload, "", "", payload_offset)?;
                    items.push(LayoutObject::from_dynamic_object(item));
                }
            }
        }
        Ok(items)
    }

    fn resolve_schema<'b>(
        &mut self,
        frame: ObjectFrame,
        class_name: &str,
        registry: &'b StreamerRegistry,
    ) -> Result<&'b StreamerSchema> {
        if frame.version == 0 {
            let checksum = self.read_u32("dynamic ROOT object")?;
            registry
                .get_by_checksum(class_name, checksum)
                .ok_or_else(|| {
                    unsupported_root_class_version(
                        class_name,
                        frame.version,
                        registry.versions(class_name),
                        None,
                        ErrorContext::default()
                            .with_class_name(class_name)
                            .with_class_version(frame.version)
                            .with_offset(frame.start_offset),
                    )
                })
        } else {
            let version = i32::from(frame.version);
            registry.get_exact(class_name, version).ok_or_else(|| {
                unsupported_root_class_version(
                    class_name,
                    frame.version,
                    registry.versions(class_name),
                    None,
                    ErrorContext::default()
                        .with_class_name(class_name)
                        .with_class_version(frame.version)
                        .with_offset(frame.start_offset),
                )
            })
        }
    }

    fn read_schema_fields(
        &mut self,
        class_name: &str,
        schema: &StreamerSchema,
        registry: &StreamerRegistry,
    ) -> Result<Vec<LayoutField>> {
        let mut fields = Vec::new();
        for element in schema.elements() {
            match element.kind() {
                StreamerElementSchemaKind::BasicType => {
                    fields.push(self.read_basic_field(class_name, element)?);
                }
                StreamerElementSchemaKind::String => {
                    fields.push(self.read_string_field(class_name, element)?);
                }
                StreamerElementSchemaKind::Base { .. } if element.name() == "TObject" => {
                    fields.extend(self.read_inline_tobject_base_fields(class_name)?);
                }
                StreamerElementSchemaKind::Base { .. } => {
                    fields.extend(self.read_base_fields(class_name, element.name(), registry)?);
                }
                StreamerElementSchemaKind::BasicPointer { .. } => {
                    return Err(self.unsupported_feature(
                        "dynamic object variable-length arrays",
                        class_name,
                        element.name(),
                    ));
                }
                StreamerElementSchemaKind::Object | StreamerElementSchemaKind::ObjectAny => {
                    fields.push(self.read_object_field(class_name, element, registry)?);
                }
                StreamerElementSchemaKind::ObjectPointer => {
                    return Err(self.unsupported_feature(
                        "dynamic object object-pointer fields",
                        class_name,
                        element.name(),
                    ));
                }
                StreamerElementSchemaKind::Stl { .. } => {
                    fields.push(self.read_stl_field(class_name, element, registry)?);
                }
            }
        }
        Ok(fields)
    }

    fn read_branch_object_schema_fields(
        &mut self,
        class_name: &str,
        schema: &StreamerSchema,
        registry: &StreamerRegistry,
    ) -> Result<Vec<LayoutField>> {
        let mut fields = Vec::new();
        for element in schema.elements() {
            match element.kind() {
                StreamerElementSchemaKind::BasicType => {
                    fields.push(self.read_basic_field(class_name, element)?);
                }
                StreamerElementSchemaKind::String => {
                    fields.push(self.read_string_field(class_name, element)?);
                }
                StreamerElementSchemaKind::Base { .. } if element.name() == "TObject" => {
                    fields.extend(self.read_inline_tobject_base_fields(class_name)?);
                }
                StreamerElementSchemaKind::Base { .. } => {
                    fields.extend(self.read_base_fields(class_name, element.name(), registry)?);
                }
                StreamerElementSchemaKind::BasicPointer { .. } => {
                    return Err(self.unsupported_feature(
                        "dynamic object variable-length arrays",
                        class_name,
                        element.name(),
                    ));
                }
                StreamerElementSchemaKind::Object | StreamerElementSchemaKind::ObjectAny => {
                    fields.push(self.read_object_field(class_name, element, registry)?);
                }
                StreamerElementSchemaKind::ObjectPointer => {
                    return Err(self.unsupported_feature(
                        "dynamic object object-pointer fields",
                        class_name,
                        element.name(),
                    ));
                }
                StreamerElementSchemaKind::Stl { .. } => {
                    fields.push(self.read_stl_field(class_name, element, registry)?);
                }
            }
        }
        Ok(fields)
    }

    fn read_memberwise_schema_fields(
        &mut self,
        class_name: &str,
        schema: &StreamerSchema,
        registry: &StreamerRegistry,
        builders: &mut [LayoutObject],
    ) -> Result<()> {
        for element in schema.elements() {
            match element.kind() {
                StreamerElementSchemaKind::BasicType => {
                    self.read_memberwise_basic_field(class_name, element, builders)?;
                }
                StreamerElementSchemaKind::String => {
                    self.read_memberwise_string_field(class_name, element, builders)?;
                }
                StreamerElementSchemaKind::Base { base_version } => {
                    if element.name() == "TObject" {
                        self.read_memberwise_tobject_base(builders)?;
                        continue;
                    }
                    let base_schema = registry
                        .get_exact(element.name(), *base_version)
                        .ok_or_else(|| {
                            unsupported_root_class_version(
                                element.name(),
                                i16::try_from(*base_version).unwrap_or(i16::MAX),
                                registry.versions(element.name()),
                                None,
                                self.context_now(class_name)
                                    .with_branch_path(element.name().to_owned()),
                            )
                        })?;
                    self.read_memberwise_schema_fields(
                        element.name(),
                        base_schema,
                        registry,
                        builders,
                    )
                    .map_err(|error| {
                        error.with_context(
                            self.context_now(class_name)
                                .with_branch_path(element.name().to_owned()),
                        )
                    })?;
                }
                StreamerElementSchemaKind::Object | StreamerElementSchemaKind::ObjectAny => {
                    self.read_memberwise_object_field(class_name, element, registry, builders)?;
                }
                StreamerElementSchemaKind::BasicPointer { .. } => {
                    return Err(self.unsupported_feature(
                        "dynamic clones array variable-length arrays",
                        class_name,
                        element.name(),
                    ));
                }
                StreamerElementSchemaKind::ObjectPointer => {
                    return Err(self.unsupported_feature(
                        "dynamic clones array object-pointer fields",
                        class_name,
                        element.name(),
                    ));
                }
                StreamerElementSchemaKind::Stl { .. } => {
                    return Err(self.unsupported_feature(
                        "dynamic clones array STL fields",
                        class_name,
                        element.name(),
                    ));
                }
            }
        }
        Ok(())
    }

    fn read_memberwise_tobject_base(&mut self, builders: &mut [LayoutObject]) -> Result<()> {
        const OBJECT_REFERENCED_BIT: u32 = 1 << 4;

        for builder in builders {
            let _version = self.read_u16("dynamic ROOT object")?;
            let unique_id = self.read_u32("dynamic ROOT object")?;
            let bits = self.read_u32("dynamic ROOT object")?;
            if bits & OBJECT_REFERENCED_BIT != 0 {
                let _pid = self.read_u16("dynamic ROOT object")?;
            }

            builder.push_field(LayoutField::new(
                "fUniqueID",
                "object unique identifier",
                LayoutValue::scalar(DynamicValue::UInt32(unique_id)),
            ));
            builder.push_field(LayoutField::new(
                "fBits",
                "status word",
                LayoutValue::scalar(DynamicValue::UInt32(bits)),
            ));
        }
        Ok(())
    }

    fn read_inline_tobject_base_fields(&mut self, class_name: &str) -> Result<Vec<LayoutField>> {
        const OBJECT_REFERENCED_BIT: u32 = 1 << 4;

        let _version = self.read_u16("dynamic ROOT object")?;
        let unique_id = self.read_u32("dynamic ROOT object")?;
        let bits = self.read_u32("dynamic ROOT object")?;
        if bits & OBJECT_REFERENCED_BIT != 0 {
            let _pid = self.read_u16("dynamic ROOT object")?;
        }

        Ok(vec![
            LayoutField::new(
                "fUniqueID",
                "object unique identifier",
                LayoutValue::scalar(DynamicValue::UInt32(unique_id)),
            ),
            LayoutField::new(
                "fBits",
                format!("{class_name} status word"),
                LayoutValue::scalar(DynamicValue::UInt32(bits)),
            ),
        ])
    }

    fn read_memberwise_basic_field(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
        builders: &mut [LayoutObject],
    ) -> Result<()> {
        for builder in builders {
            let value = if fixed_array_len(element) > 1 {
                let len = fixed_array_len(element);
                let mut values = Vec::with_capacity(len);
                for _ in 0..len {
                    values.push(self.read_scalar_value(class_name, element)?);
                }
                DynamicValue::Array(values)
            } else {
                self.read_scalar_value(class_name, element)?
            };

            builder.push_field(LayoutField::new(
                element.name().to_owned(),
                element.title().to_owned(),
                LayoutValue::from(value),
            ));
        }
        Ok(())
    }

    fn read_memberwise_string_field(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
        builders: &mut [LayoutObject],
    ) -> Result<()> {
        if element.type_name() != "TString" {
            return Err(self.unsupported_feature(
                "dynamic clones array string type",
                class_name,
                element.name(),
            ));
        }

        for builder in builders {
            builder.push_field(LayoutField::new(
                element.name().to_owned(),
                element.title().to_owned(),
                LayoutValue::scalar(DynamicValue::String(
                    self.read_tstring("dynamic ROOT object")?,
                )),
            ));
        }
        Ok(())
    }

    fn read_memberwise_object_field(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
        registry: &StreamerRegistry,
        builders: &mut [LayoutObject],
    ) -> Result<()> {
        let nested_class_name = nested_class_name(element).ok_or_else(|| {
            self.unsupported_feature(
                "dynamic clones array nested field type",
                class_name,
                element.name(),
            )
        })?;
        let nested_schema =
            resolve_latest_schema(registry, nested_class_name).ok_or_else(|| {
                unsupported_root_class_version(
                    nested_class_name,
                    0,
                    registry.versions(nested_class_name),
                    None,
                    self.context_now(class_name)
                        .with_branch_path(element.name().to_owned()),
                )
            })?;

        let mut nested_builders = (0..builders.len())
            .map(|_| LayoutObject::named(nested_class_name, element.name(), element.title()))
            .collect::<Vec<_>>();
        self.read_memberwise_schema_fields(
            nested_class_name,
            nested_schema,
            registry,
            &mut nested_builders,
        )
        .map_err(|error| {
            error.with_context(
                self.context_now(class_name)
                    .with_branch_path(element.name().to_owned()),
            )
        })?;

        for (builder, nested) in builders.iter_mut().zip(nested_builders) {
            builder.push_field(LayoutField::new(
                element.name().to_owned(),
                element.title().to_owned(),
                LayoutValue::object(nested),
            ));
        }
        Ok(())
    }

    fn read_base_fields(
        &mut self,
        class_name: &str,
        base_class_name: &str,
        registry: &StreamerRegistry,
    ) -> Result<Vec<LayoutField>> {
        let frame = self.read_frame(
            "dynamic ROOT object",
            "dynamic object byte count",
            base_class_name,
        )?;
        let schema = self.resolve_schema(frame, base_class_name, registry)?;
        let fields = self
            .read_schema_fields(base_class_name, schema, registry)
            .map_err(|error| {
                error.with_context(
                    self.context_at(frame.start_offset, class_name)
                        .with_branch_path(base_class_name.to_owned()),
                )
            })?;
        self.finish_frame(frame, "dynamic ROOT object payload", base_class_name)?;
        Ok(fields)
    }

    fn read_object_field(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
        registry: &StreamerRegistry,
    ) -> Result<LayoutField> {
        let nested_class_name = nested_class_name(element).ok_or_else(|| {
            self.unsupported_feature(
                "dynamic object nested field type",
                class_name,
                element.name(),
            )
        })?;

        let object = self
            .read_dynamic_object(nested_class_name, element.name(), element.title(), registry)
            .map_err(|error| {
                error.with_context(
                    self.context_now(class_name)
                        .with_branch_path(element.name().to_owned()),
                )
            })?;

        Ok(LayoutField::new(
            element.name().to_owned(),
            element.title().to_owned(),
            LayoutValue::object(LayoutObject::from_dynamic_object(object)),
        ))
    }

    fn read_basic_field(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
    ) -> Result<LayoutField> {
        let value = if fixed_array_len(element) > 1 {
            let len = fixed_array_len(element);
            let mut values = Vec::with_capacity(len);
            for _ in 0..len {
                values.push(self.read_scalar_value(class_name, element)?);
            }
            DynamicValue::Array(values)
        } else {
            self.read_scalar_value(class_name, element)?
        };

        Ok(LayoutField::new(
            element.name().to_owned(),
            element.title().to_owned(),
            LayoutValue::scalar(value),
        ))
    }

    fn read_string_field(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
    ) -> Result<LayoutField> {
        if element.type_name() != "TString" {
            return Err(self.unsupported_feature(
                "dynamic object string type",
                class_name,
                element.name(),
            ));
        }

        Ok(LayoutField::new(
            element.name().to_owned(),
            element.title().to_owned(),
            LayoutValue::scalar(DynamicValue::String(
                self.read_tstring("dynamic ROOT object")?,
            )),
        ))
    }

    fn read_stl_field(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
        registry: &StreamerRegistry,
    ) -> Result<LayoutField> {
        let Some(collection) = supported_stl_collection_type(element.type_name()) else {
            return Err(self.unsupported_feature(
                "dynamic object STL fields",
                class_name,
                element.name(),
            ));
        };
        Ok(LayoutField::new(
            element.name().to_owned(),
            element.title().to_owned(),
            match self.read_stl_collection_value(
                class_name,
                Some(element.name()),
                collection,
                registry,
            )? {
                LayoutValue::Vector(values) => LayoutValue::array(values),
                other => other,
            },
        ))
    }

    fn read_stl_collection_value(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        collection: SupportedStlCollection<'_>,
        registry: &StreamerRegistry,
    ) -> Result<LayoutValue> {
        let frame = self.read_frame(
            "dynamic ROOT object",
            "dynamic object byte count",
            collection.class_name(),
        )?;
        if frame.version <= 0 {
            return Err(unsupported_root_class_version(
                collection.class_name(),
                frame.version,
                None,
                None,
                self.context_for_field_at(frame.start_offset, class_name, field_name),
            ));
        }

        match collection {
            SupportedStlCollection::Vector { item_type } => {
                Ok(LayoutValue::vector(self.read_stl_vector_layout_values(
                    class_name, field_name, item_type, frame, registry,
                )?))
            }
            SupportedStlCollection::Map { pair_type } => {
                Ok(LayoutValue::map(self.read_stl_map_layout_entries(
                    class_name, field_name, pair_type, frame, registry,
                )?))
            }
        }
    }

    fn read_stl_vector_layout_values(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        item_type: &str,
        frame: ObjectFrame,
        registry: &StreamerRegistry,
    ) -> Result<Vec<LayoutValue>> {
        if is_supported_vector_object_type(item_type) && (frame.version & 0x4000) != 0 {
            return self
                .read_stl_object_layout_values(class_name, field_name, item_type, frame, registry);
        }

        let len = self.read_i32("dynamic ROOT object")?;
        let len = usize::try_from(len).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "std::vector length",
                    value: i64::from(len),
                },
                self.context_for_field_at(frame.start_offset, class_name, field_name),
            )
        })?;

        let mut values = Vec::with_capacity(len);
        for _ in 0..len {
            values.push(
                self.read_stl_item_layout_value(class_name, field_name, item_type, registry)?,
            );
        }

        self.finish_frame(frame, "dynamic ROOT object payload", "std::vector")
            .map_err(|error| {
                error.with_context(self.context_for_field_now(class_name, field_name))
            })?;
        Ok(values)
    }

    fn read_stl_object_layout_values(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        item_type: &str,
        frame: ObjectFrame,
        registry: &StreamerRegistry,
    ) -> Result<Vec<LayoutValue>> {
        let _class_version_hint = self.read_u16("dynamic ROOT object")?;
        let len = self.read_i32("dynamic ROOT object")?;
        let len = usize::try_from(len).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "std::vector length",
                    value: i64::from(len),
                },
                self.context_for_field_at(frame.start_offset, class_name, field_name),
            )
        })?;

        let schema = resolve_latest_schema(registry, item_type).ok_or_else(|| {
            unsupported_root_class_version(
                item_type,
                0,
                registry.versions(item_type),
                None,
                self.context_for_field_at(frame.start_offset, class_name, field_name),
            )
        })?;

        let mut builders = (0..len)
            .map(|_| LayoutObject::named(item_type, "", ""))
            .collect::<Vec<_>>();
        self.read_memberwise_schema_fields(item_type, schema, registry, &mut builders)
            .map_err(|error| {
                error.with_context(self.context_for_field_now(class_name, field_name))
            })?;

        self.finish_frame(frame, "dynamic ROOT object payload", "std::vector")
            .map_err(|error| {
                error.with_context(self.context_for_field_now(class_name, field_name))
            })?;

        Ok(builders.into_iter().map(LayoutValue::object).collect())
    }

    fn read_stl_map_layout_entries(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        pair_type: &str,
        frame: ObjectFrame,
        registry: &StreamerRegistry,
    ) -> Result<Vec<(LayoutValue, LayoutValue)>> {
        let _class_version_hint = self.read_u16("dynamic ROOT object")?;
        let checksum = self.read_u32("dynamic ROOT object")?;
        let len = self.read_i32("dynamic ROOT object")?;
        let len = usize::try_from(len).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "std::map length",
                    value: i64::from(len),
                },
                self.context_for_field_at(frame.start_offset, class_name, field_name),
            )
        })?;

        let schema = registry
            .get_by_checksum(pair_type, checksum)
            .ok_or_else(|| {
                unsupported_root_class_version(
                    pair_type,
                    0,
                    registry.versions(pair_type),
                    None,
                    self.context_for_field_at(frame.start_offset, class_name, field_name),
                )
            })?;

        let mut builders = (0..len)
            .map(|_| LayoutObject::named(pair_type, "", ""))
            .collect::<Vec<_>>();
        self.read_memberwise_schema_fields(pair_type, schema, registry, &mut builders)
            .map_err(|error| {
                error.with_context(self.context_for_field_now(class_name, field_name))
            })?;

        self.finish_frame(frame, "dynamic ROOT object payload", "std::map")
            .map_err(|error| {
                error.with_context(self.context_for_field_now(class_name, field_name))
            })?;

        builders.into_iter().map(layout_pair_entry).collect()
    }

    fn read_stl_item_layout_value(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        item_type: &str,
        registry: &StreamerRegistry,
    ) -> Result<LayoutValue> {
        match item_type {
            class if is_supported_vector_object_type(class) => {
                Ok(LayoutValue::object(LayoutObject::from_dynamic_object(
                    self.read_dynamic_object(class, "", "", registry)
                        .map_err(|error| {
                            error.with_context(self.context_for_field_now(class_name, field_name))
                        })?,
                )))
            }
            "TString" => Ok(LayoutValue::scalar(DynamicValue::String(
                self.read_tstring("dynamic ROOT object")?,
            ))),
            "bool" => Ok(LayoutValue::scalar(DynamicValue::Bool(
                self.read_u8("dynamic ROOT object")? != 0,
            ))),
            "char" => Ok(LayoutValue::scalar(DynamicValue::Int8(
                self.read_u8("dynamic ROOT object")? as i8,
            ))),
            "unsigned char" => Ok(LayoutValue::scalar(DynamicValue::UInt8(
                self.read_u8("dynamic ROOT object")?,
            ))),
            "short" => Ok(LayoutValue::scalar(DynamicValue::Int16(
                self.read_i16("dynamic ROOT object")?,
            ))),
            "unsigned short" => Ok(LayoutValue::scalar(DynamicValue::UInt16(
                self.read_u16("dynamic ROOT object")?,
            ))),
            "int" => Ok(LayoutValue::scalar(DynamicValue::Int32(
                self.read_i32("dynamic ROOT object")?,
            ))),
            "unsigned int" => Ok(LayoutValue::scalar(DynamicValue::UInt32(
                self.read_u32("dynamic ROOT object")?,
            ))),
            "long long" => Ok(LayoutValue::scalar(DynamicValue::Int64(
                self.read_i64("dynamic ROOT object")?,
            ))),
            "unsigned long long" => Ok(LayoutValue::scalar(DynamicValue::UInt64(
                self.read_u64("dynamic ROOT object")?,
            ))),
            "float" => Ok(LayoutValue::scalar(DynamicValue::Float32(
                self.read_f32("dynamic ROOT object")?,
            ))),
            "double" => Ok(LayoutValue::scalar(DynamicValue::Float64(
                self.read_f64("dynamic ROOT object")?,
            ))),
            _ => unreachable!("unsupported std::vector item type"),
        }
    }

    fn read_scalar_value(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
    ) -> Result<DynamicValue> {
        match element.type_name() {
            "Bool_t" | "bool" => Ok(DynamicValue::Bool(
                self.read_u8("dynamic ROOT object")? != 0,
            )),
            "Char_t" | "char" => Ok(DynamicValue::Int8(
                self.read_u8("dynamic ROOT object")? as i8
            )),
            "UChar_t" | "unsigned char" => {
                Ok(DynamicValue::UInt8(self.read_u8("dynamic ROOT object")?))
            }
            "Short_t" | "short" => Ok(DynamicValue::Int16(self.read_i16("dynamic ROOT object")?)),
            "UShort_t" | "unsigned short" => {
                Ok(DynamicValue::UInt16(self.read_u16("dynamic ROOT object")?))
            }
            "Int_t" | "Seek_t" | "Counter_t" | "int" => {
                Ok(DynamicValue::Int32(self.read_i32("dynamic ROOT object")?))
            }
            "UInt_t" | "ULong_t" | "Version_t" | "unsigned int" => {
                Ok(DynamicValue::UInt32(self.read_u32("dynamic ROOT object")?))
            }
            "Long64_t" | "long long" => {
                Ok(DynamicValue::Int64(self.read_i64("dynamic ROOT object")?))
            }
            "ULong64_t" | "unsigned long long" => {
                Ok(DynamicValue::UInt64(self.read_u64("dynamic ROOT object")?))
            }
            "Float_t" | "float" => Ok(DynamicValue::Float32(self.read_f32("dynamic ROOT object")?)),
            "Double_t" | "double" => {
                Ok(DynamicValue::Float64(self.read_f64("dynamic ROOT object")?))
            }
            other => Err(Error::Unsupported {
                kind: UnsupportedKind::LeafType {
                    root_type: other.to_owned(),
                },
                context: Box::new(self.context_now(class_name)),
            }),
        }
    }

    fn read_frame(
        &mut self,
        section: &'static str,
        field: &'static str,
        class_name: &str,
    ) -> Result<ObjectFrame> {
        self.cursor
            .read_frame(section, field, self.context_now(class_name))
    }

    fn finish_frame(
        &mut self,
        frame: ObjectFrame,
        what: &'static str,
        class_name: &str,
    ) -> Result<()> {
        self.cursor
            .finish_frame(frame, what, self.context_at(frame.start_offset, class_name))
    }

    fn read_u8(&mut self, section: &'static str) -> Result<u8> {
        self.cursor
            .read_u8(section, self.context_now(&self.object_class_name))
    }

    fn read_i16(&mut self, section: &'static str) -> Result<i16> {
        self.cursor
            .read_i16(section, self.context_now(&self.object_class_name))
    }

    fn read_u16(&mut self, section: &'static str) -> Result<u16> {
        self.cursor
            .read_u16(section, self.context_now(&self.object_class_name))
    }

    fn read_i32(&mut self, section: &'static str) -> Result<i32> {
        self.cursor
            .read_i32(section, self.context_now(&self.object_class_name))
    }

    fn read_u32(&mut self, section: &'static str) -> Result<u32> {
        self.cursor
            .read_u32(section, self.context_now(&self.object_class_name))
    }

    fn read_i64(&mut self, section: &'static str) -> Result<i64> {
        self.cursor
            .read_i64(section, self.context_now(&self.object_class_name))
    }

    fn read_u64(&mut self, section: &'static str) -> Result<u64> {
        self.cursor
            .read_u64(section, self.context_now(&self.object_class_name))
    }

    fn read_f32(&mut self, section: &'static str) -> Result<f32> {
        self.cursor
            .read_f32(section, self.context_now(&self.object_class_name))
    }

    fn read_f64(&mut self, section: &'static str) -> Result<f64> {
        self.cursor
            .read_f64(section, self.context_now(&self.object_class_name))
    }

    fn read_tstring(&mut self, section: &'static str) -> Result<String> {
        self.cursor
            .read_tstring(section, false, self.context_now(&self.object_class_name))
    }

    fn offset(&self) -> u64 {
        self.cursor.offset()
    }

    fn context_at(&self, offset: u64, class_name: &str) -> ErrorContext {
        ErrorContext::default()
            .with_class_name(class_name.to_owned())
            .with_offset(offset)
    }

    fn context_now(&self, class_name: &str) -> ErrorContext {
        self.context_at(self.offset(), class_name)
    }

    fn context_for_field_at(
        &self,
        offset: u64,
        class_name: &str,
        field_name: Option<&str>,
    ) -> ErrorContext {
        let context = self.context_at(offset, class_name);
        match field_name {
            Some(field_name) => context.with_branch_path(field_name.to_owned()),
            None => context,
        }
    }

    fn context_for_field_now(&self, class_name: &str, field_name: Option<&str>) -> ErrorContext {
        self.context_for_field_at(self.offset(), class_name, field_name)
    }

    fn unsupported_feature(&self, name: &'static str, class_name: &str, field_name: &str) -> Error {
        Error::Unsupported {
            kind: UnsupportedKind::Feature { name },
            context: Box::new(
                self.context_now(class_name)
                    .with_class_name(class_name.to_owned())
                    .with_branch_path(field_name.to_owned()),
            ),
        }
    }

    fn read_tobject(&mut self, section: &'static str) -> Result<()> {
        self.cursor
            .read_tobject_header(section, self.context_now(&self.object_class_name))
    }
}

fn fixed_array_len(element: &StreamerElementSchema) -> usize {
    if element.array_dim() <= 0 && element.array_length() <= 0 {
        return 1;
    }

    if element.array_dim() <= 0 {
        return usize::try_from(element.array_length()).unwrap_or(1).max(1);
    }

    let max_index = element.max_index();
    let dims = usize::try_from(element.array_dim()).unwrap_or(0);
    let mut len = 1_usize;
    for index in max_index.iter().take(dims) {
        let dim = usize::try_from(*index).unwrap_or(0);
        if dim == 0 {
            return 1;
        }
        len = len.saturating_mul(dim);
    }
    len.max(1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SupportedStlCollection<'a> {
    Vector { item_type: &'a str },
    Map { pair_type: &'a str },
}

impl SupportedStlCollection<'_> {
    fn class_name(self) -> &'static str {
        match self {
            Self::Vector { .. } => "std::vector",
            Self::Map { .. } => "std::map",
        }
    }
}

fn supported_stl_collection_type(type_name: &str) -> Option<SupportedStlCollection<'_>> {
    supported_vector_item_type(type_name)
        .map(|item_type| SupportedStlCollection::Vector { item_type })
        .or_else(|| {
            supported_map_pair_type(type_name)
                .map(|pair_type| SupportedStlCollection::Map { pair_type })
        })
}

fn supported_vector_item_type(type_name: &str) -> Option<&str> {
    let trimmed = type_name.trim();
    match trimmed {
        "vector<TString>" => Some("TString"),
        "vector<bool>" => Some("bool"),
        "vector<char>" => Some("char"),
        "vector<unsigned char>" => Some("unsigned char"),
        "vector<short>" => Some("short"),
        "vector<unsigned short>" => Some("unsigned short"),
        "vector<int>" => Some("int"),
        "vector<unsigned int>" => Some("unsigned int"),
        "vector<long long>" => Some("long long"),
        "vector<unsigned long long>" => Some("unsigned long long"),
        "vector<float>" => Some("float"),
        "vector<double>" => Some("double"),
        _ => vector_object_type_name(trimmed),
    }
}

fn supported_map_pair_type(type_name: &str) -> Option<&str> {
    let inner = type_name
        .trim()
        .strip_prefix("map<")?
        .strip_suffix('>')?
        .trim();
    let mut parts = inner.split(',').map(str::trim);
    let left = parts.next()?;
    let right = parts.next()?;
    if !is_supported_map_item_type(left) || !is_supported_map_item_type(right) {
        return None;
    }
    Some(match (left, right) {
        ("int", "int") => "pair<int,int>",
        ("TString", "int") => "pair<TString,int>",
        ("int", "TString") => "pair<int,TString>",
        ("TString", "TString") => "pair<TString,TString>",
        _ => return None,
    })
}

fn is_supported_map_item_type(type_name: &str) -> bool {
    matches!(type_name, "int" | "TString")
}

fn vector_object_type_name(type_name: &str) -> Option<&str> {
    let inner = type_name.strip_prefix("vector<")?.strip_suffix('>')?.trim();
    let inner = inner.split_once(',').map_or(inner, |(head, _)| head).trim();
    if inner.is_empty()
        || inner.starts_with("vector<")
        || matches!(
            inner,
            "TString"
                | "bool"
                | "char"
                | "unsigned char"
                | "short"
                | "unsigned short"
                | "int"
                | "unsigned int"
                | "long long"
                | "unsigned long long"
                | "float"
                | "double"
        )
    {
        None
    } else {
        Some(inner)
    }
}

fn layout_pair_entry(object: LayoutObject) -> Result<(LayoutValue, LayoutValue)> {
    let mut fields = object.into_fields().into_iter();
    let Some(first) = fields.next() else {
        return Err(Error::SchemaMismatch {
            expected: ExpectedType::Description("std::pair first field".to_owned()),
            found: FoundType::Description("empty pair object".to_owned()),
            context: Box::new(ErrorContext::default()),
        });
    };
    let Some(second) = fields.next() else {
        return Err(Error::SchemaMismatch {
            expected: ExpectedType::Description("std::pair second field".to_owned()),
            found: FoundType::Description("truncated pair object".to_owned()),
            context: Box::new(ErrorContext::default()),
        });
    };
    Ok((first.into_value(), second.into_value()))
}

fn is_supported_vector_object_type(type_name: &str) -> bool {
    !matches!(
        type_name,
        "TString"
            | "bool"
            | "char"
            | "unsigned char"
            | "short"
            | "unsigned short"
            | "int"
            | "unsigned int"
            | "long long"
            | "unsigned long long"
            | "float"
            | "double"
    )
}

fn clones_array_uses_objectwise_layout(bytes: &[u8]) -> bool {
    if bytes.len() >= 4 {
        let mut header = [0_u8; 4];
        header.copy_from_slice(&bytes[..4]);
        if u32::from_be_bytes(header) & 0x4000_0000 != 0 {
            return true;
        }
    }

    if bytes.len() >= 5 && bytes[0] == 1 {
        let mut header = [0_u8; 4];
        header.copy_from_slice(&bytes[1..5]);
        return u32::from_be_bytes(header) & 0x4000_0000 != 0;
    }

    false
}

fn nested_class_name(element: &StreamerElementSchema) -> Option<&str> {
    let type_name = element.type_name().trim();
    let trimmed = type_name.trim_end_matches('*').trim();
    if trimmed.is_empty() || trimmed == "BASE" {
        None
    } else {
        Some(trimmed)
    }
}

fn parse_clones_array_element(declared: &str) -> (String, Option<i32>) {
    match declared.rsplit_once(';') {
        Some((class_name, version)) => (class_name.to_owned(), version.parse::<i32>().ok()),
        None => (declared.to_owned(), None),
    }
}

fn resolve_clones_array_schema<'a>(
    registry: &'a StreamerRegistry,
    class_name: &str,
    version: Option<i32>,
    offset: u64,
) -> Result<&'a StreamerSchema> {
    if let Some(version) = version {
        return registry.get_exact(class_name, version).ok_or_else(|| {
            unsupported_root_class_version(
                class_name,
                i16::try_from(version).unwrap_or(i16::MAX),
                registry.versions(class_name),
                None,
                ErrorContext::default()
                    .with_class_name(class_name.to_owned())
                    .with_class_version(i16::try_from(version).unwrap_or(i16::MAX))
                    .with_offset(offset),
            )
        });
    }

    resolve_latest_schema(registry, class_name).ok_or_else(|| {
        unsupported_root_class_version(
            class_name,
            0,
            registry.versions(class_name),
            None,
            ErrorContext::default()
                .with_class_name(class_name.to_owned())
                .with_offset(offset),
        )
    })
}

fn resolve_clones_array_decoder(
    state: &FileState,
    registry: &StreamerRegistry,
    class_name: &str,
    version: Option<i32>,
    offset: u64,
) -> Result<std::rc::Rc<dyn crate::codec::RootObjectDecoder>> {
    if let Some(version) = version {
        let version = i16::try_from(version).unwrap_or(i16::MAX);
        return state.user_decoder(class_name, version).ok_or_else(|| {
            unsupported_root_class_version(
                class_name,
                version,
                registry.versions(class_name),
                Some(state.user_decoder_versions(class_name)),
                ErrorContext::default()
                    .with_class_name(class_name.to_owned())
                    .with_class_version(version)
                    .with_offset(offset),
            )
        });
    }

    let versions = registry.versions(class_name).unwrap_or_default();
    state
        .user_decoder_for_versions(class_name, &versions)
        .map(|(_, decoder)| decoder)
        .ok_or_else(|| {
            unsupported_root_class_version(
                class_name,
                0,
                (!versions.is_empty()).then_some(versions),
                Some(state.user_decoder_versions(class_name))
                    .filter(|decoder_versions| !decoder_versions.is_empty()),
                ErrorContext::default()
                    .with_class_name(class_name.to_owned())
                    .with_offset(offset),
            )
        })
}

fn resolve_latest_schema<'a>(
    registry: &'a StreamerRegistry,
    class_name: &str,
) -> Option<&'a StreamerSchema> {
    registry
        .versions(class_name)
        .and_then(|versions| versions.last().copied())
        .and_then(|version| registry.get_exact(class_name, i32::from(version)))
}
