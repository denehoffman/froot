use crate::dynamic::{DynamicObject, DynamicValue};
use crate::error::unsupported_root_class_version;
use crate::layout::{LayoutField, LayoutObject, LayoutValue};
use crate::rootio::streamer::{
    StreamerElementSchema, StreamerElementSchemaKind, StreamerRegistry, StreamerSchema,
};
use crate::{Error, ErrorContext, Result, UnsupportedKind};

use super::{DynamicCursor, fixed_array_len, nested_class_name};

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

impl DynamicCursor<'_> {
    pub(super) fn read_dynamic_object(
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

    pub(super) fn read_dynamic_branch_object_body(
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

    fn resolve_schema<'b>(
        &mut self,
        frame: crate::rootio::payload::ObjectFrame,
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

    pub(super) fn read_scalar_value(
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
}
