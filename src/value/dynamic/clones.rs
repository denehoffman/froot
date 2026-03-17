use crate::error::unsupported_root_class_version;
use crate::file::FileState;
use crate::layout::{LayoutField, LayoutObject, LayoutValue};
use crate::rootio::streamer::{
    StreamerElementSchema, StreamerElementSchemaKind, StreamerRegistry, StreamerSchema,
};
use crate::{Error, FormatErrorKind, Result};

use super::{
    DynamicCursor, clones_array_uses_objectwise_layout, nested_class_name,
    parse_clones_array_element, resolve_clones_array_decoder, resolve_clones_array_schema,
    resolve_latest_schema,
};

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

impl DynamicCursor<'_> {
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

    pub(super) fn read_memberwise_schema_fields(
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
                LayoutValue::scalar(crate::dynamic::DynamicValue::UInt32(unique_id)),
            ));
            builder.push_field(LayoutField::new(
                "fBits",
                "status word",
                LayoutValue::scalar(crate::dynamic::DynamicValue::UInt32(bits)),
            ));
        }
        Ok(())
    }

    fn read_memberwise_basic_field(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
        builders: &mut [LayoutObject],
    ) -> Result<()> {
        for builder in builders {
            let value = if super::fixed_array_len(element) > 1 {
                let len = super::fixed_array_len(element);
                let mut values = Vec::with_capacity(len);
                for _ in 0..len {
                    values.push(self.read_scalar_value(class_name, element)?);
                }
                crate::dynamic::DynamicValue::Array(values)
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
                LayoutValue::scalar(crate::dynamic::DynamicValue::String(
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
}
