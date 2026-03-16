use std::borrow::Cow;

use crate::Result;
use crate::dynamic::DynamicValue;
use crate::layout::LayoutValue;
use crate::root_object::layout_decode::StlLayoutDecodeBackend;
use crate::rootio::payload::ObjectFrame;
use crate::rootio::streamer::StreamerRegistry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContainerPrimitive {
    Bool,
    Char,
    UChar,
    Short,
    UShort,
    Int,
    UInt,
    LongLong,
    ULongLong,
    Float,
    Double,
}

impl ContainerPrimitive {
    pub(crate) fn type_name(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Char => "char",
            Self::UChar => "unsigned char",
            Self::Short => "short",
            Self::UShort => "unsigned short",
            Self::Int => "int",
            Self::UInt => "unsigned int",
            Self::LongLong => "long long",
            Self::ULongLong => "unsigned long long",
            Self::Float => "float",
            Self::Double => "double",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ContainerItemSchema<'a> {
    Primitive(ContainerPrimitive),
    String,
    Object(&'a str),
    Container(Box<ContainerSchema<'a>>),
}

impl<'a> ContainerItemSchema<'a> {
    pub(crate) fn type_name(&self) -> Cow<'a, str> {
        match self {
            Self::Primitive(primitive) => Cow::Borrowed(primitive.type_name()),
            Self::String => Cow::Borrowed("TString"),
            Self::Object(class_name) => Cow::Borrowed(class_name),
            Self::Container(schema) => Cow::Owned(schema.type_name()),
        }
    }
}

#[derive(Clone)]
pub(crate) struct ContainerSchema<'a> {
    codec: &'static dyn ContainerCodec,
    args: Vec<ContainerItemSchema<'a>>,
}

impl<'a> PartialEq for ContainerSchema<'a> {
    fn eq(&self, other: &Self) -> bool {
        self.codec.template_name() == other.codec.template_name() && self.args == other.args
    }
}

impl Eq for ContainerSchema<'_> {}

impl std::fmt::Debug for ContainerSchema<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContainerSchema")
            .field("type_name", &self.type_name())
            .finish()
    }
}

impl<'a> ContainerSchema<'a> {
    pub(crate) fn new(
        codec: &'static dyn ContainerCodec,
        args: Vec<ContainerItemSchema<'a>>,
    ) -> Self {
        Self { codec, args }
    }

    pub(crate) fn codec(&self) -> &'static dyn ContainerCodec {
        self.codec
    }

    pub(crate) fn args(&self) -> &[ContainerItemSchema<'a>] {
        &self.args
    }

    pub(crate) fn class_name(&self) -> &'static str {
        self.codec.class_name()
    }

    pub(crate) fn stl_type(&self) -> i32 {
        self.codec.stl_type()
    }

    pub(crate) fn type_name(&self) -> String {
        self.codec.type_name(&self.args)
    }

    pub(crate) fn vector_item(&self) -> Option<&ContainerItemSchema<'a>> {
        (self.codec.template_name() == "vector")
            .then(|| self.args.first())
            .flatten()
    }

    pub(crate) fn map_items(&self) -> Option<(&ContainerItemSchema<'a>, &ContainerItemSchema<'a>)> {
        if self.codec.template_name() != "map" {
            return None;
        }
        let [key, value] = self.args.as_slice() else {
            return None;
        };
        Some((key, value))
    }
}

pub(crate) trait ContainerCodec: Send + Sync {
    fn template_name(&self) -> &'static str;
    fn class_name(&self) -> &'static str;
    fn stl_type(&self) -> i32;
    fn arity(&self) -> usize;

    fn type_name(&self, args: &[ContainerItemSchema<'_>]) -> String {
        let joined = args
            .iter()
            .map(|item| item.type_name().into_owned())
            .collect::<Vec<_>>()
            .join(",");
        format!("{}<{}>", self.template_name(), joined)
    }

    fn supports_recursive_items(
        &self,
        args: &[ContainerItemSchema<'_>],
        supports_item: &mut dyn FnMut(&ContainerItemSchema<'_>) -> bool,
    ) -> bool;

    fn matches_dynamic_value(
        &self,
        value: &DynamicValue,
        args: &[ContainerItemSchema<'_>],
        matches_item: &mut dyn FnMut(&DynamicValue, &ContainerItemSchema<'_>) -> bool,
    ) -> bool;

    fn decode_layout_value(
        &self,
        backend: &mut dyn StlLayoutDecodeBackend,
        class_name: &str,
        field_name: Option<&str>,
        args: &[ContainerItemSchema<'_>],
        frame: ObjectFrame,
        registry: &StreamerRegistry,
    ) -> Result<LayoutValue>;

    fn decode_inline_item(
        &self,
        backend: &mut dyn StlLayoutDecodeBackend,
        class_name: &str,
        field_name: Option<&str>,
        args: &[ContainerItemSchema<'_>],
        registry: &StreamerRegistry,
    ) -> Result<LayoutValue>;
}

struct VectorCodec;
struct MapCodec;

static VECTOR_CODEC: VectorCodec = VectorCodec;
static MAP_CODEC: MapCodec = MapCodec;
static CODECS: [&dyn ContainerCodec; 2] = [&VECTOR_CODEC, &MAP_CODEC];

impl ContainerCodec for VectorCodec {
    fn template_name(&self) -> &'static str {
        "vector"
    }

    fn class_name(&self) -> &'static str {
        "std::vector"
    }

    fn stl_type(&self) -> i32 {
        1
    }

    fn arity(&self) -> usize {
        1
    }

    fn supports_recursive_items(
        &self,
        args: &[ContainerItemSchema<'_>],
        supports_item: &mut dyn FnMut(&ContainerItemSchema<'_>) -> bool,
    ) -> bool {
        let [item] = args else {
            return false;
        };
        supports_item(item)
    }

    fn matches_dynamic_value(
        &self,
        value: &DynamicValue,
        args: &[ContainerItemSchema<'_>],
        matches_item: &mut dyn FnMut(&DynamicValue, &ContainerItemSchema<'_>) -> bool,
    ) -> bool {
        let [item] = args else {
            return false;
        };
        match value {
            DynamicValue::Vector(values) => values.iter().all(|value| matches_item(value, item)),
            _ => false,
        }
    }

    fn decode_layout_value(
        &self,
        backend: &mut dyn StlLayoutDecodeBackend,
        class_name: &str,
        field_name: Option<&str>,
        args: &[ContainerItemSchema<'_>],
        frame: ObjectFrame,
        registry: &StreamerRegistry,
    ) -> Result<LayoutValue> {
        let [item] = args else {
            unreachable!("vector codec arity should be validated at parse time");
        };
        Ok(LayoutValue::vector(backend.read_vector_values(
            class_name, field_name, item, frame, registry,
        )?))
    }

    fn decode_inline_item(
        &self,
        backend: &mut dyn StlLayoutDecodeBackend,
        class_name: &str,
        field_name: Option<&str>,
        args: &[ContainerItemSchema<'_>],
        registry: &StreamerRegistry,
    ) -> Result<LayoutValue> {
        let [item] = args else {
            unreachable!("vector codec arity should be validated at parse time");
        };
        Ok(LayoutValue::vector(backend.read_inline_vector_values(
            class_name, field_name, item, registry,
        )?))
    }
}

impl ContainerCodec for MapCodec {
    fn template_name(&self) -> &'static str {
        "map"
    }

    fn class_name(&self) -> &'static str {
        "std::map"
    }

    fn stl_type(&self) -> i32 {
        4
    }

    fn arity(&self) -> usize {
        2
    }

    fn supports_recursive_items(
        &self,
        args: &[ContainerItemSchema<'_>],
        supports_item: &mut dyn FnMut(&ContainerItemSchema<'_>) -> bool,
    ) -> bool {
        let [key, value] = args else {
            return false;
        };
        supports_item(key) && supports_item(value)
    }

    fn matches_dynamic_value(
        &self,
        value: &DynamicValue,
        args: &[ContainerItemSchema<'_>],
        matches_item: &mut dyn FnMut(&DynamicValue, &ContainerItemSchema<'_>) -> bool,
    ) -> bool {
        let [key, item] = args else {
            return false;
        };
        match value {
            DynamicValue::Map(entries) => entries.iter().all(|(entry_key, entry_value)| {
                matches_item(entry_key, key) && matches_item(entry_value, item)
            }),
            _ => false,
        }
    }

    fn decode_layout_value(
        &self,
        backend: &mut dyn StlLayoutDecodeBackend,
        class_name: &str,
        field_name: Option<&str>,
        args: &[ContainerItemSchema<'_>],
        frame: ObjectFrame,
        registry: &StreamerRegistry,
    ) -> Result<LayoutValue> {
        let [key, value] = args else {
            unreachable!("map codec arity should be validated at parse time");
        };
        Ok(LayoutValue::map(backend.read_map_entries(
            class_name, field_name, key, value, frame, registry,
        )?))
    }

    fn decode_inline_item(
        &self,
        backend: &mut dyn StlLayoutDecodeBackend,
        class_name: &str,
        field_name: Option<&str>,
        args: &[ContainerItemSchema<'_>],
        registry: &StreamerRegistry,
    ) -> Result<LayoutValue> {
        let [key, value] = args else {
            unreachable!("map codec arity should be validated at parse time");
        };
        Ok(LayoutValue::map(backend.read_inline_map_entries(
            class_name, field_name, key, value, registry,
        )?))
    }
}

pub(crate) fn parse_container_schema(type_name: &str) -> Option<ContainerSchema<'_>> {
    let trimmed = type_name.trim();
    for codec in CODECS {
        if let Some(inner) = trimmed
            .strip_prefix(codec.template_name())
            .and_then(|inner| inner.strip_prefix('<'))
            .and_then(|inner| inner.strip_suffix('>'))
        {
            let args = split_template_args(inner);
            if args.len() != codec.arity() {
                return None;
            }
            let parsed = args
                .into_iter()
                .map(parse_container_item_schema)
                .collect::<Option<Vec<_>>>()?;
            return Some(ContainerSchema::new(codec, parsed));
        }
    }
    None
}

pub(crate) fn parse_container_item_schema(type_name: &str) -> Option<ContainerItemSchema<'_>> {
    let trimmed = type_name.trim();
    if let Some(schema) = parse_container_schema(trimmed) {
        return Some(ContainerItemSchema::Container(Box::new(schema)));
    }

    match trimmed {
        "TString" => Some(ContainerItemSchema::String),
        "bool" => Some(ContainerItemSchema::Primitive(ContainerPrimitive::Bool)),
        "char" => Some(ContainerItemSchema::Primitive(ContainerPrimitive::Char)),
        "unsigned char" => Some(ContainerItemSchema::Primitive(ContainerPrimitive::UChar)),
        "short" => Some(ContainerItemSchema::Primitive(ContainerPrimitive::Short)),
        "unsigned short" => Some(ContainerItemSchema::Primitive(ContainerPrimitive::UShort)),
        "int" => Some(ContainerItemSchema::Primitive(ContainerPrimitive::Int)),
        "unsigned int" => Some(ContainerItemSchema::Primitive(ContainerPrimitive::UInt)),
        "long long" => Some(ContainerItemSchema::Primitive(ContainerPrimitive::LongLong)),
        "unsigned long long" => Some(ContainerItemSchema::Primitive(
            ContainerPrimitive::ULongLong,
        )),
        "float" => Some(ContainerItemSchema::Primitive(ContainerPrimitive::Float)),
        "double" => Some(ContainerItemSchema::Primitive(ContainerPrimitive::Double)),
        _ if trimmed.is_empty() => None,
        _ => Some(ContainerItemSchema::Object(trimmed)),
    }
}

fn split_template_args(inner: &str) -> Vec<&str> {
    let mut args = Vec::new();
    let mut depth = 0_i32;
    let mut start = 0_usize;
    for (index, ch) in inner.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => {
                args.push(inner[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        args.push(tail);
    }
    args
}
