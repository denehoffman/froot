use crate::dynamic::DynamicValue;
use crate::layout::{LayoutField, LayoutObject, LayoutValue};
use crate::rootio::payload::ObjectFrame;
use crate::rootio::streamer::{StreamerElementSchema, StreamerRegistry, StreamerSchema};
use crate::value::container::{ContainerItemSchema, ContainerSchema, parse_container_schema};
use crate::value::layout_decode::StlLayoutDecodeBackend;
use crate::{Error, Result, UnsupportedKind};

use super::{DynamicCursor, resolve_latest_schema};

pub(crate) fn decode_dynamic_stl_value(
    payload: &[u8],
    type_name: &str,
    offset: u64,
    registry: &StreamerRegistry,
) -> Result<DynamicValue> {
    let mut cursor = DynamicCursor::new(payload, offset, type_name.to_owned());
    cursor.read_dynamic_stl_container_value(type_name, registry)
}

impl DynamicCursor<'_> {
    fn read_dynamic_stl_container_value(
        &mut self,
        type_name: &str,
        registry: &StreamerRegistry,
    ) -> Result<DynamicValue> {
        let Some(collection) = parse_container_schema(type_name) else {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "dynamic object STL fields",
                },
                context: Box::new(self.context_now(type_name)),
            });
        };
        Ok(self
            .read_stl_collection_layout_value(type_name, None, collection, registry)?
            .into_dynamic_value())
    }

    pub(super) fn read_stl_field(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
        registry: &StreamerRegistry,
    ) -> Result<LayoutField> {
        let Some(collection) = parse_container_schema(element.type_name()) else {
            return Err(self.unsupported_feature(
                "dynamic object STL fields",
                class_name,
                element.name(),
            ));
        };
        Ok(LayoutField::new(
            element.name().to_owned(),
            element.title().to_owned(),
            self.read_stl_collection_layout_value(
                class_name,
                Some(element.name()),
                collection,
                registry,
            )?,
        ))
    }

    fn read_stl_memberwise_layout_objects(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        element_class_name: &str,
        element_schema: &StreamerSchema,
        len: usize,
        registry: &StreamerRegistry,
    ) -> Result<Vec<LayoutObject>> {
        let mut builders = (0..len)
            .map(|_| LayoutObject::named(element_class_name, "", ""))
            .collect::<Vec<_>>();
        self.read_memberwise_schema_fields(
            element_class_name,
            element_schema,
            registry,
            &mut builders,
        )
        .map_err(|error| error.with_context(self.context_for_field_now(class_name, field_name)))?;

        Ok(builders)
    }

    fn read_inline_container_item_impl(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        schema: &ContainerSchema<'_>,
        registry: &StreamerRegistry,
    ) -> Result<LayoutValue> {
        schema
            .codec()
            .decode_inline_item(self, class_name, field_name, schema.args(), registry)
    }
}

impl StlLayoutDecodeBackend for DynamicCursor<'_> {
    fn read_collection_frame(
        &mut self,
        collection: &ContainerSchema<'_>,
        _class_name: &str,
        _field_name: Option<&str>,
    ) -> Result<ObjectFrame> {
        self.read_frame(
            "dynamic ROOT object",
            "dynamic object byte count",
            collection.class_name(),
        )
    }

    fn finish_collection_frame(
        &mut self,
        frame: ObjectFrame,
        what: &'static str,
        class_name: &str,
        field_name: Option<&str>,
    ) -> Result<()> {
        self.finish_frame(frame, what, class_name)
            .map_err(|error| error.with_context(self.context_for_field_now(class_name, field_name)))
    }

    fn read_collection_u8(&mut self) -> Result<u8> {
        self.read_u8("dynamic ROOT object")
    }

    fn read_collection_u16(&mut self) -> Result<u16> {
        self.read_u16("dynamic ROOT object")
    }

    fn read_collection_i32(&mut self) -> Result<i32> {
        self.read_i32("dynamic ROOT object")
    }

    fn read_collection_u32(&mut self) -> Result<u32> {
        self.read_u32("dynamic ROOT object")
    }

    fn read_collection_i64(&mut self) -> Result<i64> {
        self.read_i64("dynamic ROOT object")
    }

    fn read_collection_u64(&mut self) -> Result<u64> {
        self.read_u64("dynamic ROOT object")
    }

    fn read_collection_i16(&mut self) -> Result<i16> {
        self.read_i16("dynamic ROOT object")
    }

    fn read_collection_f32(&mut self) -> Result<f32> {
        self.read_f32("dynamic ROOT object")
    }

    fn read_collection_f64(&mut self) -> Result<f64> {
        self.read_f64("dynamic ROOT object")
    }

    fn read_collection_tstring(&mut self) -> Result<String> {
        self.read_tstring("dynamic ROOT object")
    }

    fn field_context_at(
        &self,
        offset: u64,
        class_name: &str,
        field_name: Option<&str>,
    ) -> crate::ErrorContext {
        self.context_for_field_at(offset, class_name, field_name)
    }

    fn read_object_item(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        item_class_name: &str,
        registry: &StreamerRegistry,
    ) -> Result<LayoutObject> {
        self.read_dynamic_object(item_class_name, "", "", registry)
            .map(LayoutObject::from_dynamic_object)
            .map_err(|error| error.with_context(self.context_for_field_now(class_name, field_name)))
    }

    fn read_memberwise_object_layout_values(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        item_class_name: &str,
        frame: ObjectFrame,
        registry: &StreamerRegistry,
    ) -> Result<Vec<LayoutValue>> {
        let _class_version_hint = self.read_u16("dynamic ROOT object")?;
        let len = self.read_len_i32(
            "std::vector length",
            frame.start_offset,
            class_name,
            field_name,
        )?;

        let schema = resolve_latest_schema(registry, item_class_name).ok_or_else(|| {
            crate::error::unsupported_root_class_version(
                item_class_name,
                0,
                registry.versions(item_class_name),
                None,
                self.context_for_field_at(frame.start_offset, class_name, field_name),
            )
        })?;

        let values = self
            .read_stl_memberwise_layout_objects(
                class_name,
                field_name,
                item_class_name,
                schema,
                len,
                registry,
            )?
            .into_iter()
            .map(LayoutValue::object)
            .collect();

        self.finish_collection_frame(
            frame,
            "dynamic ROOT object payload",
            "std::vector",
            field_name,
        )?;
        Ok(values)
    }

    fn read_memberwise_container_values(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        schema: &ContainerSchema<'_>,
        frame: ObjectFrame,
        registry: &StreamerRegistry,
    ) -> Result<Vec<LayoutValue>> {
        let len = self.read_len_i32(
            "std::vector length",
            frame.start_offset,
            class_name,
            field_name,
        )?;

        let mut values = Vec::with_capacity(len);
        for _ in 0..len {
            values.push(
                self.read_inline_container_item_impl(class_name, field_name, schema, registry)?,
            );
        }

        self.finish_collection_frame(
            frame,
            "dynamic ROOT object payload",
            "std::vector",
            field_name,
        )?;
        Ok(values)
    }

    fn read_inline_container_item(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        schema: &ContainerSchema<'_>,
        registry: &StreamerRegistry,
    ) -> Result<LayoutValue> {
        self.read_inline_container_item_impl(class_name, field_name, schema, registry)
    }

    fn read_inline_map_entries(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        _key: &ContainerItemSchema<'_>,
        _value: &ContainerItemSchema<'_>,
        _registry: &StreamerRegistry,
    ) -> Result<Vec<(LayoutValue, LayoutValue)>> {
        Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "nested STL maps in dynamic object fields",
            },
            context: Box::new(self.context_for_field_now(class_name, field_name)),
        })
    }
}
