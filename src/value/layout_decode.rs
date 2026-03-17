use crate::dynamic::DynamicValue;
use crate::error::unsupported_root_class_version;
use crate::layout::{LayoutObject, LayoutValue};
use crate::rootio::payload::ObjectFrame;
use crate::rootio::streamer::StreamerRegistry;
use crate::value::container::{ContainerItemSchema, ContainerPrimitive, ContainerSchema};
use crate::{Error, ErrorContext, FormatErrorKind, Result};

pub(crate) trait StlLayoutDecodeBackend {
    fn read_collection_frame(
        &mut self,
        collection: &ContainerSchema<'_>,
        class_name: &str,
        field_name: Option<&str>,
    ) -> Result<ObjectFrame>;

    fn finish_collection_frame(
        &mut self,
        frame: ObjectFrame,
        what: &'static str,
        class_name: &str,
        field_name: Option<&str>,
    ) -> Result<()>;

    fn read_collection_u8(&mut self) -> Result<u8>;
    fn read_collection_u16(&mut self) -> Result<u16>;
    fn read_collection_i32(&mut self) -> Result<i32>;
    fn read_collection_u32(&mut self) -> Result<u32>;
    fn read_collection_i64(&mut self) -> Result<i64>;
    fn read_collection_u64(&mut self) -> Result<u64>;
    fn read_collection_i16(&mut self) -> Result<i16>;
    fn read_collection_f32(&mut self) -> Result<f32>;
    fn read_collection_f64(&mut self) -> Result<f64>;
    fn read_collection_tstring(&mut self) -> Result<String>;

    fn field_context_at(
        &self,
        offset: u64,
        class_name: &str,
        field_name: Option<&str>,
    ) -> ErrorContext;

    fn read_object_item(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        item_class_name: &str,
        registry: &StreamerRegistry,
    ) -> Result<LayoutObject>;

    fn read_memberwise_object_layout_values(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        item_class_name: &str,
        frame: ObjectFrame,
        registry: &StreamerRegistry,
    ) -> Result<Vec<LayoutValue>>;

    fn read_memberwise_container_values(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        schema: &ContainerSchema<'_>,
        frame: ObjectFrame,
        registry: &StreamerRegistry,
    ) -> Result<Vec<LayoutValue>>;

    fn read_inline_container_item(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        schema: &ContainerSchema<'_>,
        registry: &StreamerRegistry,
    ) -> Result<LayoutValue>;

    fn read_stl_collection_layout_value(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        collection: ContainerSchema<'_>,
        registry: &StreamerRegistry,
    ) -> Result<LayoutValue>
    where
        Self: Sized,
    {
        let frame = self.read_collection_frame(&collection, class_name, field_name)?;
        if frame.version <= 0 {
            return Err(unsupported_root_class_version(
                collection.class_name(),
                frame.version,
                None,
                None,
                self.field_context_at(frame.start_offset, class_name, field_name),
            ));
        }

        collection.codec().decode_layout_value(
            self,
            class_name,
            field_name,
            collection.args(),
            frame,
            registry,
        )
    }

    fn read_vector_values(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        item: &ContainerItemSchema<'_>,
        frame: ObjectFrame,
        registry: &StreamerRegistry,
    ) -> Result<Vec<LayoutValue>> {
        if let ContainerItemSchema::Object(item_type) = item
            && (frame.version & 0x4000) != 0
        {
            return self.read_memberwise_object_layout_values(
                class_name, field_name, item_type, frame, registry,
            );
        }
        if let ContainerItemSchema::Container(collection) = item
            && (frame.version & 0x4000) != 0
        {
            return self.read_memberwise_container_values(
                class_name,
                field_name,
                collection.as_ref(),
                frame,
                registry,
            );
        }

        let len = self.read_len_i32(
            "std::vector length",
            frame.start_offset,
            class_name,
            field_name,
        )?;

        let mut values = Vec::with_capacity(len);
        for _ in 0..len {
            values.push(self.read_stl_item_layout_value(class_name, field_name, item, registry)?);
        }

        self.finish_collection_frame(
            frame,
            "dynamic ROOT object payload",
            "std::vector",
            field_name,
        )?;
        Ok(values)
    }

    fn read_map_entries(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        key: &ContainerItemSchema<'_>,
        value: &ContainerItemSchema<'_>,
        frame: ObjectFrame,
        registry: &StreamerRegistry,
    ) -> Result<Vec<(LayoutValue, LayoutValue)>> {
        let _class_version_hint = self.read_collection_u16()?;
        let _checksum = self.read_collection_u32()?;
        let len = self.read_len_i32(
            "std::map length",
            frame.start_offset,
            class_name,
            field_name,
        )?;

        let mut keys = Vec::with_capacity(len);
        for _ in 0..len {
            keys.push(self.read_stl_item_layout_value(class_name, field_name, key, registry)?);
        }

        let mut values = Vec::with_capacity(len);
        for _ in 0..len {
            values.push(self.read_stl_item_layout_value(class_name, field_name, value, registry)?);
        }

        self.finish_collection_frame(frame, "dynamic ROOT object payload", "std::map", field_name)?;
        Ok(keys.into_iter().zip(values).collect())
    }

    fn read_stl_item_layout_value(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        item: &ContainerItemSchema<'_>,
        registry: &StreamerRegistry,
    ) -> Result<LayoutValue> {
        match item {
            ContainerItemSchema::Object(item_class_name) => Ok(LayoutValue::object(
                self.read_object_item(class_name, field_name, item_class_name, registry)?,
            )),
            ContainerItemSchema::Container(collection) => self.read_inline_container_item(
                class_name,
                field_name,
                collection.as_ref(),
                registry,
            ),
            ContainerItemSchema::String => Ok(LayoutValue::scalar(DynamicValue::String(
                self.read_collection_tstring()?,
            ))),
            ContainerItemSchema::Primitive(ContainerPrimitive::Bool) => Ok(LayoutValue::scalar(
                DynamicValue::Bool(self.read_collection_u8()? != 0),
            )),
            ContainerItemSchema::Primitive(ContainerPrimitive::Char) => Ok(LayoutValue::scalar(
                DynamicValue::Int8(self.read_collection_u8()? as i8),
            )),
            ContainerItemSchema::Primitive(ContainerPrimitive::UChar) => Ok(LayoutValue::scalar(
                DynamicValue::UInt8(self.read_collection_u8()?),
            )),
            ContainerItemSchema::Primitive(ContainerPrimitive::Short) => Ok(LayoutValue::scalar(
                DynamicValue::Int16(self.read_collection_i16()?),
            )),
            ContainerItemSchema::Primitive(ContainerPrimitive::UShort) => Ok(LayoutValue::scalar(
                DynamicValue::UInt16(self.read_collection_u16()?),
            )),
            ContainerItemSchema::Primitive(ContainerPrimitive::Int) => Ok(LayoutValue::scalar(
                DynamicValue::Int32(self.read_collection_i32()?),
            )),
            ContainerItemSchema::Primitive(ContainerPrimitive::UInt) => Ok(LayoutValue::scalar(
                DynamicValue::UInt32(self.read_collection_u32()?),
            )),
            ContainerItemSchema::Primitive(ContainerPrimitive::LongLong) => Ok(
                LayoutValue::scalar(DynamicValue::Int64(self.read_collection_i64()?)),
            ),
            ContainerItemSchema::Primitive(ContainerPrimitive::ULongLong) => Ok(
                LayoutValue::scalar(DynamicValue::UInt64(self.read_collection_u64()?)),
            ),
            ContainerItemSchema::Primitive(ContainerPrimitive::Float) => Ok(LayoutValue::scalar(
                DynamicValue::Float32(self.read_collection_f32()?),
            )),
            ContainerItemSchema::Primitive(ContainerPrimitive::Double) => Ok(LayoutValue::scalar(
                DynamicValue::Float64(self.read_collection_f64()?),
            )),
        }
    }

    fn read_len_i32(
        &mut self,
        field: &'static str,
        offset: u64,
        class_name: &str,
        field_name: Option<&str>,
    ) -> Result<usize> {
        let len = self.read_collection_i32()?;
        usize::try_from(len).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::from(len),
                },
                self.field_context_at(offset, class_name, field_name),
            )
        })
    }

    fn read_inline_vector_values(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        item: &ContainerItemSchema<'_>,
        registry: &StreamerRegistry,
    ) -> Result<Vec<LayoutValue>> {
        let len = self.read_collection_i32()?;
        let len = usize::try_from(len).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "std::vector length",
                    value: i64::from(len),
                },
                self.field_context_at(0, class_name, field_name),
            )
        })?;
        let mut values = Vec::with_capacity(len);
        for _ in 0..len {
            values.push(self.read_stl_item_layout_value(class_name, field_name, item, registry)?);
        }
        Ok(values)
    }

    fn read_inline_map_entries(
        &mut self,
        class_name: &str,
        field_name: Option<&str>,
        _key: &ContainerItemSchema<'_>,
        _value: &ContainerItemSchema<'_>,
        _registry: &StreamerRegistry,
    ) -> Result<Vec<(LayoutValue, LayoutValue)>>;
}
