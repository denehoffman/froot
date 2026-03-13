use crate::error::unsupported_root_class_version;
use crate::rootio::streamer::{
    StreamerElementSchema, StreamerElementSchemaKind, StreamerRegistry, StreamerSchema,
};
use crate::{Error, ErrorContext, FormatErrorKind, Result, UnsupportedKind};

const BYTE_COUNT_MASK: u32 = 0x4000_0000;

/// Dynamically decoded ROOT object described by `TStreamerInfo`.
#[derive(Clone, Debug, PartialEq)]
pub struct DynamicObject {
    class_name: String,
    name: String,
    title: String,
    fields: Vec<DynamicField>,
}

impl DynamicObject {
    /// Returns the ROOT class name declared by the streamer schema.
    #[must_use]
    pub fn class_name(&self) -> &str {
        &self.class_name
    }

    /// Returns the object name from the containing key metadata.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the object title from the containing key metadata.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the decoded field list in schema order.
    #[must_use]
    pub fn fields(&self) -> &[DynamicField] {
        &self.fields
    }

    /// Returns one decoded field by its schema name.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&DynamicField> {
        self.fields.iter().find(|field| field.name() == name)
    }
}

/// Dynamically decoded field from an auto-streamed ROOT object.
#[derive(Clone, Debug, PartialEq)]
pub struct DynamicField {
    name: String,
    title: String,
    value: DynamicValue,
}

impl DynamicField {
    /// Returns the field name from `TStreamerElement`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the field title from `TStreamerElement`.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the decoded field value.
    #[must_use]
    pub fn value(&self) -> &DynamicValue {
        &self.value
    }
}

/// Dynamically decoded value from an auto-streamed ROOT object.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DynamicValue {
    Bool(bool),
    Int8(i8),
    UInt8(u8),
    Int16(i16),
    UInt16(u16),
    Int32(i32),
    UInt32(u32),
    Int64(i64),
    UInt64(u64),
    Float32(f32),
    Float64(f64),
    String(String),
    Object(Box<DynamicObject>),
    Array(Vec<DynamicValue>),
}

impl DynamicValue {
    /// Returns the nested dynamic object when this value is an object field.
    #[must_use]
    pub fn as_object(&self) -> Option<&DynamicObject> {
        match self {
            Self::Object(object) => Some(object),
            Self::Bool(_)
            | Self::Int8(_)
            | Self::UInt8(_)
            | Self::Int16(_)
            | Self::UInt16(_)
            | Self::Int32(_)
            | Self::UInt32(_)
            | Self::Int64(_)
            | Self::UInt64(_)
            | Self::Float32(_)
            | Self::Float64(_)
            | Self::String(_)
            | Self::Array(_) => None,
        }
    }
}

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

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DynamicClonesArrayData {
    pub(crate) name: String,
    pub(crate) element_class_name: String,
    pub(crate) element_class_version: Option<i32>,
    pub(crate) items: Vec<DynamicObject>,
}

pub(crate) fn decode_dynamic_clones_array(
    payload: &[u8],
    offset: u64,
    registry: &StreamerRegistry,
) -> Result<DynamicClonesArrayData> {
    let mut cursor = DynamicCursor::new(payload, offset, "TClonesArray".to_owned());
    cursor.read_dynamic_clones_array(registry)
}

#[derive(Clone, Copy, Debug)]
struct Frame {
    end: usize,
    version: i16,
    start_offset: u64,
}

struct DynamicCursor<'a> {
    bytes: &'a [u8],
    position: usize,
    base_offset: u64,
    object_class_name: String,
}

impl<'a> DynamicCursor<'a> {
    fn new(bytes: &'a [u8], base_offset: u64, object_class_name: String) -> Self {
        Self {
            bytes,
            position: 0,
            base_offset,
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

        Ok(DynamicObject {
            class_name: class_name.to_owned(),
            name: name.to_owned(),
            title: title.to_owned(),
            fields,
        })
    }

    fn read_dynamic_clones_array(
        &mut self,
        registry: &StreamerRegistry,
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
        let schema = resolve_clones_array_schema(
            registry,
            &element_class_name,
            element_class_version,
            frame.start_offset,
        )?;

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
            .map(|_| DynamicObjectBuilder::new(&element_class_name))
            .collect::<Vec<_>>();
        self.read_memberwise_schema_fields(&element_class_name, schema, registry, &mut builders)?;
        self.finish_frame(frame, "dynamic ROOT object payload", "TClonesArray")?;

        Ok(DynamicClonesArrayData {
            name,
            element_class_name,
            element_class_version,
            items: builders
                .into_iter()
                .map(DynamicObjectBuilder::finish)
                .collect(),
        })
    }

    fn resolve_schema<'b>(
        &mut self,
        frame: Frame,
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
    ) -> Result<Vec<DynamicField>> {
        let mut fields = Vec::new();
        for element in schema.elements() {
            match element.kind() {
                StreamerElementSchemaKind::BasicType => {
                    fields.push(self.read_basic_field(class_name, element)?);
                }
                StreamerElementSchemaKind::String => {
                    fields.push(self.read_string_field(class_name, element)?);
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
                    return Err(self.unsupported_feature(
                        "dynamic object STL fields",
                        class_name,
                        element.name(),
                    ));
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
        builders: &mut [DynamicObjectBuilder],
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

    fn read_memberwise_tobject_base(
        &mut self,
        builders: &mut [DynamicObjectBuilder],
    ) -> Result<()> {
        const OBJECT_REFERENCED_BIT: u32 = 1 << 4;

        for builder in builders {
            let _version = self.read_u16("dynamic ROOT object")?;
            let unique_id = self.read_u32("dynamic ROOT object")?;
            let bits = self.read_u32("dynamic ROOT object")?;
            if bits & OBJECT_REFERENCED_BIT != 0 {
                let _pid = self.read_u16("dynamic ROOT object")?;
            }

            builder.fields.push(DynamicField {
                name: "fUniqueID".to_owned(),
                title: "object unique identifier".to_owned(),
                value: DynamicValue::UInt32(unique_id),
            });
            builder.fields.push(DynamicField {
                name: "fBits".to_owned(),
                title: "status word".to_owned(),
                value: DynamicValue::UInt32(bits),
            });
        }
        Ok(())
    }

    fn read_memberwise_basic_field(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
        builders: &mut [DynamicObjectBuilder],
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

            builder.fields.push(DynamicField {
                name: element.name().to_owned(),
                title: element.title().to_owned(),
                value,
            });
        }
        Ok(())
    }

    fn read_memberwise_string_field(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
        builders: &mut [DynamicObjectBuilder],
    ) -> Result<()> {
        if element.type_name() != "TString" {
            return Err(self.unsupported_feature(
                "dynamic clones array string type",
                class_name,
                element.name(),
            ));
        }

        for builder in builders {
            builder.fields.push(DynamicField {
                name: element.name().to_owned(),
                title: element.title().to_owned(),
                value: DynamicValue::String(self.read_tstring("dynamic ROOT object")?),
            });
        }
        Ok(())
    }

    fn read_memberwise_object_field(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
        registry: &StreamerRegistry,
        builders: &mut [DynamicObjectBuilder],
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
                    self.context_now(class_name)
                        .with_branch_path(element.name().to_owned()),
                )
            })?;

        let mut nested_builders = (0..builders.len())
            .map(|_| {
                DynamicObjectBuilder::named(nested_class_name, element.name(), element.title())
            })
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
            builder.fields.push(DynamicField {
                name: element.name().to_owned(),
                title: element.title().to_owned(),
                value: DynamicValue::Object(Box::new(nested.finish())),
            });
        }
        Ok(())
    }

    fn read_base_fields(
        &mut self,
        class_name: &str,
        base_class_name: &str,
        registry: &StreamerRegistry,
    ) -> Result<Vec<DynamicField>> {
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
    ) -> Result<DynamicField> {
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

        Ok(DynamicField {
            name: element.name().to_owned(),
            title: element.title().to_owned(),
            value: DynamicValue::Object(Box::new(object)),
        })
    }

    fn read_basic_field(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
    ) -> Result<DynamicField> {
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

        Ok(DynamicField {
            name: element.name().to_owned(),
            title: element.title().to_owned(),
            value,
        })
    }

    fn read_string_field(
        &mut self,
        class_name: &str,
        element: &StreamerElementSchema,
    ) -> Result<DynamicField> {
        if element.type_name() != "TString" {
            return Err(self.unsupported_feature(
                "dynamic object string type",
                class_name,
                element.name(),
            ));
        }

        Ok(DynamicField {
            name: element.name().to_owned(),
            title: element.title().to_owned(),
            value: DynamicValue::String(self.read_tstring("dynamic ROOT object")?),
        })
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
    ) -> Result<Frame> {
        let start_offset = self.offset();
        let byte_count = self.read_u32(section)?;
        if byte_count & BYTE_COUNT_MASK == 0 {
            return Err(Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::from(byte_count),
                },
                self.context_at(start_offset, class_name),
            ));
        }

        let remaining = usize::try_from(byte_count & !BYTE_COUNT_MASK).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::MAX,
                },
                self.context_at(start_offset, class_name),
            )
        })?;
        let end = self.position.checked_add(remaining).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::MAX,
                },
                self.context_at(start_offset, class_name),
            )
        })?;
        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                self.context_at(start_offset, class_name),
            ));
        }

        let version = self.read_i16(section)?;
        Ok(Frame {
            end,
            version,
            start_offset,
        })
    }

    fn finish_frame(&mut self, frame: Frame, what: &'static str, class_name: &str) -> Result<()> {
        if self.position != frame.end {
            return Err(Error::format(
                FormatErrorKind::ImpossibleRange { what },
                self.context_at(frame.start_offset, class_name),
            ));
        }
        Ok(())
    }

    fn read_u8(&mut self, section: &'static str) -> Result<u8> {
        Ok(self.read_array::<1>(section)?[0])
    }

    fn read_i16(&mut self, section: &'static str) -> Result<i16> {
        Ok(i16::from_be_bytes(self.read_array::<2>(section)?))
    }

    fn read_u16(&mut self, section: &'static str) -> Result<u16> {
        Ok(u16::from_be_bytes(self.read_array::<2>(section)?))
    }

    fn read_i32(&mut self, section: &'static str) -> Result<i32> {
        Ok(i32::from_be_bytes(self.read_array::<4>(section)?))
    }

    fn read_u32(&mut self, section: &'static str) -> Result<u32> {
        Ok(u32::from_be_bytes(self.read_array::<4>(section)?))
    }

    fn read_i64(&mut self, section: &'static str) -> Result<i64> {
        Ok(i64::from_be_bytes(self.read_array::<8>(section)?))
    }

    fn read_u64(&mut self, section: &'static str) -> Result<u64> {
        Ok(u64::from_be_bytes(self.read_array::<8>(section)?))
    }

    fn read_f32(&mut self, section: &'static str) -> Result<f32> {
        Ok(f32::from_bits(self.read_u32(section)?))
    }

    fn read_f64(&mut self, section: &'static str) -> Result<f64> {
        Ok(f64::from_bits(self.read_u64(section)?))
    }

    fn read_tstring(&mut self, section: &'static str) -> Result<String> {
        let len = self.read_u8(section)?;
        let len = if len == u8::MAX {
            usize::try_from(self.read_u32(section)?).map_err(|_| {
                Error::format(
                    FormatErrorKind::InvalidLength {
                        field: "TString length",
                        value: i64::MAX,
                    },
                    self.context_now(&self.object_class_name),
                )
            })?
        } else {
            usize::from(len)
        };

        if len == 0 {
            return Ok(String::new());
        }

        let bytes = self.read_bytes(len, section)?;
        std::str::from_utf8(bytes).map(str::to_owned).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidUtf8,
                self.context_now(&self.object_class_name),
            )
        })
    }

    fn read_array<const N: usize>(&mut self, section: &'static str) -> Result<[u8; N]> {
        let bytes = self.read_bytes(N, section)?;
        let mut array = [0_u8; N];
        array.copy_from_slice(bytes);
        Ok(array)
    }

    fn read_bytes(&mut self, len: usize, section: &'static str) -> Result<&'a [u8]> {
        let end = self.position.checked_add(len).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "dynamic object cursor",
                    value: i64::MAX,
                },
                self.context_now(&self.object_class_name),
            )
        })?;
        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                self.context_now(&self.object_class_name),
            ));
        }

        let bytes = &self.bytes[self.position..end];
        self.position = end;
        Ok(bytes)
    }

    fn offset(&self) -> u64 {
        self.base_offset + u64::try_from(self.position).unwrap_or(u64::MAX)
    }

    fn context_at(&self, offset: u64, class_name: &str) -> ErrorContext {
        ErrorContext::default()
            .with_class_name(class_name.to_owned())
            .with_offset(offset)
    }

    fn context_now(&self, class_name: &str) -> ErrorContext {
        self.context_at(self.offset(), class_name)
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
        const OBJECT_REFERENCED_BIT: u32 = 1 << 4;

        let _tobject_version = self.read_u16(section)?;
        let _unique_id = self.read_u32(section)?;
        let bits = self.read_u32(section)?;
        if bits & OBJECT_REFERENCED_BIT != 0 {
            let _pid = self.read_u16(section)?;
        }
        Ok(())
    }
}

struct DynamicObjectBuilder {
    class_name: String,
    name: String,
    title: String,
    fields: Vec<DynamicField>,
}

impl DynamicObjectBuilder {
    fn new(class_name: &str) -> Self {
        Self::named(class_name, "", "")
    }

    fn named(class_name: &str, name: &str, title: &str) -> Self {
        Self {
            class_name: class_name.to_owned(),
            name: name.to_owned(),
            title: title.to_owned(),
            fields: Vec::new(),
        }
    }

    fn finish(self) -> DynamicObject {
        DynamicObject {
            class_name: self.class_name,
            name: self.name,
            title: self.title,
            fields: self.fields,
        }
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
