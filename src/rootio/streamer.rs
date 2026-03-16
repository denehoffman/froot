use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::OnceLock;

use crate::dynamic::{DynamicField, DynamicObject, DynamicValue};
use crate::rootio::classes::common::{TNamedV1, TObjArrayV3};
use crate::rootio::refs::{BYTE_COUNT_MASK, ObjectRefState, ReadObjectRefBackend};
use crate::rootio::write::{WriteBuffer, WriteContext, wrap_object_any_new_class};
use crate::rootio::{RootObjectCodec, encode_framed_object};
use crate::{Error, ErrorContext, FormatErrorKind, Result, UnsupportedKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) struct StreamerDesc {
    pub(crate) class_name: &'static str,
    pub(crate) version: i16,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StreamerRegistry {
    classes: BTreeMap<String, BTreeMap<i32, StreamerSchema>>,
}

#[cfg_attr(not(test), allow(dead_code))]
impl StreamerRegistry {
    pub(crate) fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.classes.values().map(BTreeMap::len).sum()
    }

    pub(crate) fn get_exact(&self, class_name: &str, version: i32) -> Option<&StreamerSchema> {
        self.classes.get(class_name)?.get(&version)
    }

    pub(crate) fn get_latest(&self, class_name: &str) -> Option<&StreamerSchema> {
        self.classes.get(class_name)?.values().next_back()
    }

    pub(crate) fn get_by_checksum(
        &self,
        class_name: &str,
        checksum: u32,
    ) -> Option<&StreamerSchema> {
        self.classes
            .get(class_name)?
            .values()
            .find(|schema| schema.checksum() == checksum)
    }

    pub(crate) fn versions(&self, class_name: &str) -> Option<Vec<i16>> {
        self.classes.get(class_name).map(|versions| {
            versions
                .keys()
                .filter_map(|version| i16::try_from(*version).ok())
                .collect()
        })
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &StreamerSchema> {
        self.classes.values().flat_map(BTreeMap::values)
    }

    fn insert(&mut self, schema: StreamerSchema) {
        self.classes
            .entry(schema.class_name.clone())
            .or_default()
            .insert(schema.version, schema);
    }

    pub(crate) fn register_schema(&mut self, schema: StreamerSchema) {
        self.insert(schema);
    }

    pub(crate) fn extend_from(&mut self, other: &StreamerRegistry) {
        for schema in other.iter() {
            self.insert(schema.clone());
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StreamerSchema {
    class_name: String,
    version: i32,
    checksum: u32,
    elements: Vec<StreamerElementSchema>,
}

#[cfg_attr(not(test), allow(dead_code))]
impl StreamerSchema {
    pub(crate) fn new(
        class_name: String,
        version: i32,
        checksum: u32,
        elements: Vec<StreamerElementSchema>,
    ) -> Self {
        Self {
            class_name,
            version,
            checksum,
            elements,
        }
    }

    pub(crate) fn class_name(&self) -> &str {
        &self.class_name
    }

    pub(crate) fn version(&self) -> i32 {
        self.version
    }

    pub(crate) fn checksum(&self) -> u32 {
        self.checksum
    }

    pub(crate) fn elements(&self) -> &[StreamerElementSchema] {
        &self.elements
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        class_name: &str,
        version: i32,
        elements: Vec<StreamerElementSchema>,
    ) -> Self {
        Self {
            class_name: class_name.to_owned(),
            version,
            checksum: 0,
            elements,
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StreamerElementSchema {
    class_name: String,
    name: String,
    title: String,
    type_code: i32,
    type_name: String,
    size: i32,
    array_length: i32,
    array_dim: i32,
    max_index: [i32; 5],
    kind: StreamerElementSchemaKind,
}

#[cfg_attr(not(test), allow(dead_code))]
impl StreamerElementSchema {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        class_name: String,
        name: String,
        title: String,
        type_code: i32,
        type_name: String,
        size: i32,
        array_length: i32,
        array_dim: i32,
        max_index: [i32; 5],
        kind: StreamerElementSchemaKind,
    ) -> Self {
        Self {
            class_name,
            name,
            title,
            type_code,
            type_name,
            size,
            array_length,
            array_dim,
            max_index,
            kind,
        }
    }

    pub(crate) fn class_name(&self) -> &str {
        &self.class_name
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn title(&self) -> &str {
        &self.title
    }

    pub(crate) fn type_code(&self) -> i32 {
        self.type_code
    }

    pub(crate) fn type_name(&self) -> &str {
        &self.type_name
    }

    pub(crate) fn size(&self) -> i32 {
        self.size
    }

    pub(crate) fn array_length(&self) -> i32 {
        self.array_length
    }

    pub(crate) fn array_dim(&self) -> i32 {
        self.array_dim
    }

    pub(crate) fn max_index(&self) -> &[i32; 5] {
        &self.max_index
    }

    pub(crate) fn kind(&self) -> &StreamerElementSchemaKind {
        &self.kind
    }

    #[cfg(test)]
    pub(crate) fn basic_type_for_test(name: &str, type_name: &str) -> Self {
        Self {
            class_name: "TStreamerBasicType".to_owned(),
            name: name.to_owned(),
            title: String::new(),
            type_code: 0,
            type_name: type_name.to_owned(),
            size: 0,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
            kind: StreamerElementSchemaKind::BasicType,
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StreamerElementSchemaKind {
    Base {
        base_version: i32,
    },
    BasicType,
    BasicPointer {
        count_name: String,
        count_class: String,
        count_version: i32,
    },
    Object,
    ObjectAny,
    ObjectPointer,
    String,
    Stl {
        stl_type: i32,
        c_type: i32,
    },
}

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
    supported_stl_collection_type(type_name).is_some_and(|collection| {
        match (stl_type, collection) {
            (1, SupportedStlCollection::Vector { item }) => {
                supported_dynamic_stl_item(item, registry)
            }
            (4, SupportedStlCollection::Map { key, value }) => {
                supported_dynamic_stl_item(key, registry)
                    && supported_dynamic_stl_item(value, registry)
            }
            _ => false,
        }
    })
}

fn supported_dynamic_stl_item(item: SupportedStlItem<'_>, registry: &StreamerRegistry) -> bool {
    match item {
        SupportedStlItem::Primitive(_) | SupportedStlItem::String => true,
        SupportedStlItem::Object(class_name) => registry
            .versions(class_name)
            .and_then(|versions| versions.last().copied())
            .and_then(|version| registry.get_exact(class_name, i32::from(version)))
            .is_some_and(|nested_schema| supports_dynamic_schema(nested_schema, registry)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SupportedStlPrimitive {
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

impl SupportedStlPrimitive {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SupportedStlItem<'a> {
    Primitive(SupportedStlPrimitive),
    String,
    Object(&'a str),
}

impl<'a> SupportedStlItem<'a> {
    pub(crate) fn type_name(self) -> &'a str {
        match self {
            Self::Primitive(primitive) => primitive.type_name(),
            Self::String => "TString",
            Self::Object(class_name) => class_name,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SupportedStlCollection<'a> {
    Vector {
        item: SupportedStlItem<'a>,
    },
    Map {
        key: SupportedStlItem<'a>,
        value: SupportedStlItem<'a>,
    },
}

impl SupportedStlCollection<'_> {
    pub(crate) fn class_name(self) -> &'static str {
        match self {
            Self::Vector { .. } => "std::vector",
            Self::Map { .. } => "std::map",
        }
    }
}

pub(crate) fn supported_stl_collection_type(type_name: &str) -> Option<SupportedStlCollection<'_>> {
    let trimmed = type_name.trim();
    if let Some(inner) = trimmed
        .strip_prefix("vector<")
        .and_then(|inner| inner.strip_suffix('>'))
    {
        let args = split_template_args(inner);
        let [item] = args.as_slice() else {
            return None;
        };
        return supported_stl_item_type(item).map(|item| SupportedStlCollection::Vector { item });
    }

    if let Some(inner) = trimmed
        .strip_prefix("map<")
        .and_then(|inner| inner.strip_suffix('>'))
    {
        let args = split_template_args(inner);
        let [key, value] = args.as_slice() else {
            return None;
        };
        return Some(SupportedStlCollection::Map {
            key: supported_stl_item_type(key)?,
            value: supported_stl_item_type(value)?,
        });
    }

    None
}

pub(crate) fn stl_pair_type_name(key: SupportedStlItem<'_>, value: SupportedStlItem<'_>) -> String {
    format!("pair<{},{}>", key.type_name(), value.type_name())
}

fn supported_stl_item_type(type_name: &str) -> Option<SupportedStlItem<'_>> {
    let trimmed = type_name.trim();
    match trimmed {
        "TString" => Some(SupportedStlItem::String),
        "bool" => Some(SupportedStlItem::Primitive(SupportedStlPrimitive::Bool)),
        "char" => Some(SupportedStlItem::Primitive(SupportedStlPrimitive::Char)),
        "unsigned char" => Some(SupportedStlItem::Primitive(SupportedStlPrimitive::UChar)),
        "short" => Some(SupportedStlItem::Primitive(SupportedStlPrimitive::Short)),
        "unsigned short" => Some(SupportedStlItem::Primitive(SupportedStlPrimitive::UShort)),
        "int" => Some(SupportedStlItem::Primitive(SupportedStlPrimitive::Int)),
        "unsigned int" => Some(SupportedStlItem::Primitive(SupportedStlPrimitive::UInt)),
        "long long" => Some(SupportedStlItem::Primitive(SupportedStlPrimitive::LongLong)),
        "unsigned long long" => Some(SupportedStlItem::Primitive(
            SupportedStlPrimitive::ULongLong,
        )),
        "float" => Some(SupportedStlItem::Primitive(SupportedStlPrimitive::Float)),
        "double" => Some(SupportedStlItem::Primitive(SupportedStlPrimitive::Double)),
        _ if trimmed.is_empty()
            || trimmed.starts_with("vector<")
            || trimmed.starts_with("map<") =>
        {
            None
        }
        _ => Some(SupportedStlItem::Object(trimmed)),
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

fn nested_class_name(type_name: &str) -> Option<&str> {
    let trimmed = type_name.trim().trim_end_matches('*').trim();
    if trimmed.is_empty() || trimmed == "BASE" {
        None
    } else {
        Some(trimmed)
    }
}

pub(crate) fn tree_writer_streamer_info_payload() -> &'static [u8] {
    static PAYLOAD: OnceLock<Vec<u8>> = OnceLock::new();
    PAYLOAD
        .get_or_init(build_tree_writer_streamer_info_payload)
        .as_slice()
}

pub(crate) fn tree_and_dynamic_writer_streamer_info_payload(
    objects: &[DynamicObject],
    user_registry: &StreamerRegistry,
) -> Result<Vec<u8>> {
    let mut encoded = Vec::new();
    encoded.extend(TREE_WRITER_STREAMERS.iter().map(|info| {
        wrap_object_any_new_class(
            "TStreamerInfo",
            &encode_framed_object(&TStreamerInfoV9 { info }),
        )
    }));

    let infos = collect_dynamic_streamer_info(objects, user_registry)?;
    encoded.extend(infos.iter().map(|info| {
        wrap_object_any_new_class(
            "TStreamerInfo",
            &encode_framed_object(&OwnedTStreamerInfoV9 { info }),
        )
    }));

    Ok(encode_framed_object(&TListV5 {
        name: "TList",
        objects: encoded,
    }))
}

pub(crate) fn dynamic_writer_streamer_info_payload(
    objects: &[DynamicObject],
    user_registry: &StreamerRegistry,
) -> Result<Vec<u8>> {
    let infos = collect_dynamic_streamer_info(objects, user_registry)?;
    let objects = infos
        .iter()
        .map(|info| {
            wrap_object_any_new_class(
                "TStreamerInfo",
                &encode_framed_object(&OwnedTStreamerInfoV9 { info }),
            )
        })
        .collect();

    Ok(encode_framed_object(&TListV5 {
        name: "TList",
        objects,
    }))
}

pub(crate) fn dynamic_writer_streamer_registry(
    objects: &[DynamicObject],
    user_registry: &StreamerRegistry,
) -> Result<StreamerRegistry> {
    let infos = collect_dynamic_streamer_info(objects, user_registry)?;
    let mut registry = user_registry.clone();
    for info in infos {
        registry.register_schema(StreamerSchema::new(
            info.class_name,
            info.class_version,
            info.checksum,
            info.elements
                .into_iter()
                .map(streamer_element_schema_from_owned)
                .collect(),
        ));
    }
    Ok(registry)
}

pub(crate) fn ensure_generated_dynamic_schema(
    registry: &mut StreamerRegistry,
    object: &DynamicObject,
    include_tobject_base: bool,
) -> Result<()> {
    let mut pending = vec![(object.clone(), include_tobject_base)];
    let mut infos = BTreeMap::<String, OwnedStreamerInfoDef>::new();

    while let Some((object, include_tobject_base)) = pending.pop() {
        if registry.get_latest(object.class_name()).is_some()
            || infos.contains_key(object.class_name())
        {
            continue;
        }

        collect_nested_dynamic_objects(&mut pending, &object, false);

        let mut elements = Vec::new();
        if include_tobject_base {
            elements.push(dynamic_streamer_base_element("TObject", 1));
        }
        for field in object.fields() {
            elements.push(dynamic_field_to_streamer_element(field)?);
        }

        infos.insert(
            object.class_name().to_owned(),
            OwnedStreamerInfoDef {
                class_name: object.class_name().to_owned(),
                class_version: 1,
                checksum: generated_streamer_checksum(
                    object.class_name(),
                    &elements,
                    &infos,
                    registry,
                ),
                elements,
            },
        );
    }

    for info in infos.into_values() {
        registry.register_schema(StreamerSchema::new(
            info.class_name,
            info.class_version,
            info.checksum,
            info.elements
                .into_iter()
                .map(streamer_element_schema_from_owned)
                .collect(),
        ));
    }

    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn decode_streamer_registry(
    payload: &[u8],
    offset: u64,
    displacement: u32,
) -> Result<StreamerRegistry> {
    StreamerCursor::new(payload, offset, displacement).read_streamer_registry()
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
enum ParsedStreamerObject {
    StreamerInfo(StreamerSchema),
    StreamerElement(StreamerElementSchema),
    ObjArray(Vec<Option<ParsedStreamerObject>>),
    List(Vec<Option<ParsedStreamerObject>>),
    Ignored,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug)]
struct NamedFields {
    name: String,
    title: String,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug)]
struct StreamerElementFields {
    named: NamedFields,
    type_code: i32,
    size: i32,
    array_length: i32,
    array_dim: i32,
    max_index: [i32; 5],
    type_name: String,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug)]
struct Frame {
    end: usize,
    version: i16,
    start_offset: u64,
}

#[cfg_attr(not(test), allow(dead_code))]
struct StreamerCursor<'a> {
    bytes: &'a [u8],
    position: usize,
    base_offset: u64,
    displacement: u32,
    refs: Rc<ObjectRefState<ParsedStreamerObject>>,
}

#[cfg_attr(not(test), allow(dead_code))]
impl<'a> StreamerCursor<'a> {
    fn new(bytes: &'a [u8], base_offset: u64, displacement: u32) -> Self {
        Self {
            bytes,
            position: 0,
            base_offset,
            displacement,
            refs: Rc::new(ObjectRefState::default()),
        }
    }

    fn read_streamer_registry(&mut self) -> Result<StreamerRegistry> {
        let objects = self.read_tlist("StreamerInfo payload")?;
        let mut registry = StreamerRegistry::default();
        for object in objects.into_iter().flatten() {
            match object {
                ParsedStreamerObject::StreamerInfo(info) => registry.insert(info),
                ParsedStreamerObject::StreamerElement(_)
                | ParsedStreamerObject::ObjArray(_)
                | ParsedStreamerObject::List(_)
                | ParsedStreamerObject::Ignored => {}
            }
        }
        Ok(registry)
    }

    fn read_tlist(&mut self, section: &'static str) -> Result<Vec<Option<ParsedStreamerObject>>> {
        const OBJECT_REFERENCED_BIT: u32 = 1 << 4;

        let frame = self.read_frame(section, "TList")?;
        self.expect_version("TList", frame, 5)?;

        let _tobject_version = self.read_u16(section)?;
        let _unique_id = self.read_u32(section)?;
        let bits = self.read_u32(section)?;
        if bits & OBJECT_REFERENCED_BIT != 0 {
            let _pid = self.read_u16(section)?;
        }

        let _name = self.read_tstring(section)?;
        let nobjects = self.read_len_i32("TList::fSize", section)?;
        let mut objects = Vec::with_capacity(nobjects);
        for _ in 0..nobjects {
            objects.push(self.read_object_any(section)?);
            let _option = self.read_tstring(section)?;
        }

        self.finish_frame(frame, "TList payload")?;
        Ok(objects)
    }

    fn read_tstreamer_info(&mut self, section: &'static str) -> Result<StreamerSchema> {
        let frame = self.read_frame(section, "TStreamerInfo")?;
        self.expect_version("TStreamerInfo", frame, 9)?;

        let named = self.read_tnamed(section)?;
        let checksum = self.read_u32(section)?;
        let version = self.read_i32(section)?;
        let elements = self.read_object_any(section)?;

        self.finish_frame(frame, "TStreamerInfo payload")?;

        let elements = match elements {
            Some(ParsedStreamerObject::ObjArray(objects)) => objects
                .into_iter()
                .flatten()
                .map(|object| match object {
                    ParsedStreamerObject::StreamerElement(element) => Ok(element),
                    ParsedStreamerObject::StreamerInfo(_)
                    | ParsedStreamerObject::ObjArray(_)
                    | ParsedStreamerObject::List(_)
                    | ParsedStreamerObject::Ignored => {
                        Err(self.format(FormatErrorKind::InvalidStreamerInfo, frame.start_offset))
                    }
                })
                .collect::<Result<Vec<_>>>()?,
            None => Vec::new(),
            Some(_) => {
                return Err(self.format(FormatErrorKind::InvalidStreamerInfo, frame.start_offset));
            }
        };

        Ok(StreamerSchema {
            class_name: named.name,
            version,
            checksum,
            elements,
        })
    }

    fn read_tstreamer_element_v4(
        &mut self,
        section: &'static str,
    ) -> Result<StreamerElementFields> {
        let frame = self.read_frame(section, "TStreamerElement")?;
        self.expect_version("TStreamerElement", frame, 4)?;
        let named = self.read_tnamed(section)?;
        let type_code = self.read_i32(section)?;
        let size = self.read_i32(section)?;
        let array_length = self.read_i32(section)?;
        let array_dim = self.read_i32(section)?;
        let mut max_index = [0_i32; 5];
        for index in &mut max_index {
            *index = self.read_i32(section)?;
        }
        let type_name = self.read_tstring(section)?;
        self.finish_frame(frame, "TStreamerElement payload")?;
        Ok(StreamerElementFields {
            named,
            type_code,
            size,
            array_length,
            array_dim,
            max_index,
            type_name,
        })
    }

    fn read_tstreamer_element_base(
        &mut self,
        section: &'static str,
    ) -> Result<StreamerElementSchema> {
        let frame = self.read_frame(section, "TStreamerBase")?;
        self.expect_version("TStreamerBase", frame, 3)?;
        let fields = self.read_tstreamer_element_v4(section)?;
        let base_version = self.read_i32(section)?;
        self.finish_frame(frame, "TStreamerBase payload")?;
        Ok(StreamerElementSchema {
            class_name: "TStreamerBase".to_owned(),
            name: fields.named.name,
            title: fields.named.title,
            type_code: fields.type_code,
            type_name: fields.type_name,
            size: fields.size,
            array_length: fields.array_length,
            array_dim: fields.array_dim,
            max_index: fields.max_index,
            kind: StreamerElementSchemaKind::Base { base_version },
        })
    }

    fn read_tstreamer_basic_type(
        &mut self,
        section: &'static str,
    ) -> Result<StreamerElementSchema> {
        let frame = self.read_frame(section, "TStreamerBasicType")?;
        self.expect_version("TStreamerBasicType", frame, 2)?;
        let fields = self.read_tstreamer_element_v4(section)?;
        self.finish_frame(frame, "TStreamerBasicType payload")?;
        Ok(StreamerElementSchema {
            class_name: "TStreamerBasicType".to_owned(),
            name: fields.named.name,
            title: fields.named.title,
            type_code: fields.type_code,
            type_name: fields.type_name,
            size: fields.size,
            array_length: fields.array_length,
            array_dim: fields.array_dim,
            max_index: fields.max_index,
            kind: StreamerElementSchemaKind::BasicType,
        })
    }

    fn read_tstreamer_basic_pointer(
        &mut self,
        section: &'static str,
    ) -> Result<StreamerElementSchema> {
        let frame = self.read_frame(section, "TStreamerBasicPointer")?;
        self.expect_version("TStreamerBasicPointer", frame, 2)?;
        let fields = self.read_tstreamer_element_v4(section)?;
        let count_version = self.read_i32(section)?;
        let count_name = self.read_tstring(section)?;
        let count_class = self.read_tstring(section)?;
        self.finish_frame(frame, "TStreamerBasicPointer payload")?;
        Ok(StreamerElementSchema {
            class_name: "TStreamerBasicPointer".to_owned(),
            name: fields.named.name,
            title: fields.named.title,
            type_code: fields.type_code,
            type_name: fields.type_name,
            size: fields.size,
            array_length: fields.array_length,
            array_dim: fields.array_dim,
            max_index: fields.max_index,
            kind: StreamerElementSchemaKind::BasicPointer {
                count_name,
                count_class,
                count_version,
            },
        })
    }

    fn read_tstreamer_object_like(
        &mut self,
        class_name: &'static str,
        expected_version: i16,
        kind: StreamerElementSchemaKind,
        section: &'static str,
    ) -> Result<StreamerElementSchema> {
        let frame = self.read_frame(section, class_name)?;
        self.expect_version(class_name, frame, expected_version)?;
        let fields = self.read_tstreamer_element_v4(section)?;
        self.finish_frame(frame, "streamer element payload")?;
        Ok(StreamerElementSchema {
            class_name: class_name.to_owned(),
            name: fields.named.name,
            title: fields.named.title,
            type_code: fields.type_code,
            type_name: fields.type_name,
            size: fields.size,
            array_length: fields.array_length,
            array_dim: fields.array_dim,
            max_index: fields.max_index,
            kind,
        })
    }

    fn read_tstreamer_stl(&mut self, section: &'static str) -> Result<StreamerElementSchema> {
        let frame = self.read_frame(section, "TStreamerSTL")?;
        self.expect_version("TStreamerSTL", frame, 3)?;
        let fields = self.read_tstreamer_element_v4(section)?;
        let stl_type = self.read_i32(section)?;
        let c_type = self.read_i32(section)?;
        self.finish_frame(frame, "TStreamerSTL payload")?;
        Ok(StreamerElementSchema {
            class_name: "TStreamerSTL".to_owned(),
            name: fields.named.name,
            title: fields.named.title,
            type_code: fields.type_code,
            type_name: fields.type_name,
            size: fields.size,
            array_length: fields.array_length,
            array_dim: fields.array_dim,
            max_index: fields.max_index,
            kind: StreamerElementSchemaKind::Stl { stl_type, c_type },
        })
    }

    fn read_tnamed(&mut self, section: &'static str) -> Result<NamedFields> {
        let frame = self.read_frame(section, "TNamed")?;
        if !(1..=4).contains(&frame.version) {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::RootClassVersion {
                    class_name: "TNamed".to_owned(),
                    version: frame.version,
                },
                context: Box::new(
                    ErrorContext::default()
                        .with_offset(frame.start_offset)
                        .with_class_name("TNamed")
                        .with_class_version(frame.version),
                ),
            });
        }
        self.read_tobject(section)?;
        let name = self.read_tstring(section)?;
        let title = self.read_tstring(section)?;
        self.finish_frame(frame, "TNamed payload")?;
        Ok(NamedFields { name, title })
    }

    fn read_tobject(&mut self, section: &'static str) -> Result<()> {
        const OBJECT_REFERENCED_BIT: u32 = 1 << 4;

        let _version = self.read_u16(section)?;
        let _unique_id = self.read_u32(section)?;
        let bits = self.read_u32(section)?;
        if bits & OBJECT_REFERENCED_BIT != 0 {
            let _pid = self.read_u16(section)?;
        }
        Ok(())
    }

    fn read_tobj_string(&mut self, section: &'static str) -> Result<()> {
        let frame = self.read_frame(section, "TObjString")?;
        if frame.version < 1 {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::RootClassVersion {
                    class_name: "TObjString".to_owned(),
                    version: frame.version,
                },
                context: Box::new(
                    ErrorContext::default()
                        .with_offset(frame.start_offset)
                        .with_class_name("TObjString")
                        .with_class_version(frame.version),
                ),
            });
        }
        self.read_tobject(section)?;
        let _string = self.read_tstring(section)?;
        self.finish_frame(frame, "TObjString payload")
    }

    fn read_obj_array(
        &mut self,
        section: &'static str,
    ) -> Result<Vec<Option<ParsedStreamerObject>>> {
        let frame = self.read_frame(section, "TObjArray")?;
        self.expect_version("TObjArray", frame, 3)?;
        self.read_tobject(section)?;
        let _name = self.read_tstring(section)?;
        let nobjects = self.read_len_i32("TObjArray::nobjects", section)?;
        let _lower_bound = self.read_i32(section)?;
        let mut objects = Vec::with_capacity(nobjects);
        for _ in 0..nobjects {
            objects.push(self.read_object_any(section)?);
        }
        self.finish_frame(frame, "TObjArray payload")?;
        Ok(objects)
    }

    fn read_object_any(&mut self, section: &'static str) -> Result<Option<ParsedStreamerObject>> {
        let refs = Rc::clone(&self.refs);
        refs.read_object_any(
            self.displacement,
            self,
            section,
            |backend, class_name, section| backend.read_object_by_class(class_name, section),
        )
    }

    fn read_object_by_class(
        &mut self,
        class_name: &str,
        section: &'static str,
    ) -> Result<ParsedStreamerObject> {
        match class_name {
            "TStreamerInfo" => self
                .read_tstreamer_info(section)
                .map(ParsedStreamerObject::StreamerInfo),
            "TStreamerBase" => self
                .read_tstreamer_element_base(section)
                .map(ParsedStreamerObject::StreamerElement),
            "TStreamerBasicType" => self
                .read_tstreamer_basic_type(section)
                .map(ParsedStreamerObject::StreamerElement),
            "TStreamerBasicPointer" => self
                .read_tstreamer_basic_pointer(section)
                .map(ParsedStreamerObject::StreamerElement),
            "TStreamerObject" => self
                .read_tstreamer_object_like(
                    "TStreamerObject",
                    2,
                    StreamerElementSchemaKind::Object,
                    section,
                )
                .map(ParsedStreamerObject::StreamerElement),
            "TStreamerObjectAny" => self
                .read_tstreamer_object_like(
                    "TStreamerObjectAny",
                    2,
                    StreamerElementSchemaKind::ObjectAny,
                    section,
                )
                .map(ParsedStreamerObject::StreamerElement),
            "TStreamerObjectPointer" => self
                .read_tstreamer_object_like(
                    "TStreamerObjectPointer",
                    2,
                    StreamerElementSchemaKind::ObjectPointer,
                    section,
                )
                .map(ParsedStreamerObject::StreamerElement),
            "TStreamerString" => self
                .read_tstreamer_object_like(
                    "TStreamerString",
                    2,
                    StreamerElementSchemaKind::String,
                    section,
                )
                .map(ParsedStreamerObject::StreamerElement),
            "TStreamerSTL" => self
                .read_tstreamer_stl(section)
                .map(ParsedStreamerObject::StreamerElement),
            "TList" => self.read_tlist(section).map(ParsedStreamerObject::List),
            "TObjString" => self
                .read_tobj_string(section)
                .map(|_| ParsedStreamerObject::Ignored),
            "TObjArray" => self
                .read_obj_array(section)
                .map(ParsedStreamerObject::ObjArray),
            other => Err(Error::Unsupported {
                kind: UnsupportedKind::RootClass {
                    class_name: other.to_owned(),
                },
                context: Box::new(
                    ErrorContext::default()
                        .with_offset(self.offset())
                        .with_class_name(other),
                ),
            }),
        }
    }

    fn read_frame(&mut self, section: &'static str, field: &'static str) -> Result<Frame> {
        let start_offset = self.offset();
        let byte_count = self.read_u32(section)?;
        if byte_count & BYTE_COUNT_MASK == 0 {
            return Err(self.format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::from(byte_count),
                },
                start_offset,
            ));
        }

        let remaining = usize::try_from(byte_count & !BYTE_COUNT_MASK).map_err(|_| {
            self.format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::MAX,
                },
                start_offset,
            )
        })?;
        let end = self.position.checked_add(remaining).ok_or_else(|| {
            self.format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::MAX,
                },
                start_offset,
            )
        })?;
        if end > self.bytes.len() {
            return Err(self.format(FormatErrorKind::Truncated { section }, start_offset));
        }

        let version = self.read_i16(section)?;
        Ok(Frame {
            end,
            version,
            start_offset,
        })
    }

    fn finish_frame(&mut self, frame: Frame, what: &'static str) -> Result<()> {
        if self.position != frame.end {
            return Err(self.format(
                FormatErrorKind::ImpossibleRange { what },
                frame.start_offset,
            ));
        }
        Ok(())
    }

    fn expect_version(&self, class_name: &str, frame: Frame, expected: i16) -> Result<()> {
        if frame.version != expected {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::RootClassVersion {
                    class_name: class_name.to_owned(),
                    version: frame.version,
                },
                context: Box::new(
                    ErrorContext::default()
                        .with_offset(frame.start_offset)
                        .with_class_name(class_name)
                        .with_class_version(frame.version),
                ),
            });
        }
        Ok(())
    }

    fn read_len_i32(&mut self, field: &'static str, section: &'static str) -> Result<usize> {
        let value = self.read_i32(section)?;
        usize::try_from(value).map_err(|_| {
            self.format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::from(value),
                },
                self.offset(),
            )
        })
    }

    fn read_cstring(&mut self, section: &'static str) -> Result<String> {
        let start = self.position;
        while self.position < self.bytes.len() && self.bytes[self.position] != 0 {
            self.position += 1;
        }
        if self.position >= self.bytes.len() {
            return Err(self.format(FormatErrorKind::Truncated { section }, self.offset()));
        }
        let bytes = &self.bytes[start..self.position];
        self.position += 1;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| self.format(FormatErrorKind::InvalidUtf8, self.offset()))
    }

    fn read_tstring(&mut self, section: &'static str) -> Result<String> {
        let len = self.read_u8(section)?;
        let len = if len == u8::MAX {
            usize::try_from(self.read_u32(section)?).map_err(|_| {
                self.format(
                    FormatErrorKind::InvalidLength {
                        field: "TString length",
                        value: i64::MAX,
                    },
                    self.offset(),
                )
            })?
        } else {
            usize::from(len)
        };

        if len == 0 {
            return Ok(String::new());
        }

        let bytes = self.read_bytes(len, section)?;
        let end = bytes
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(bytes.len());
        std::str::from_utf8(&bytes[..end])
            .map(str::to_owned)
            .map_err(|_| self.format(FormatErrorKind::InvalidUtf8, self.offset()))
    }

    fn read_u8(&mut self, section: &'static str) -> Result<u8> {
        Ok(self.read_array::<1>(section)?[0])
    }

    fn read_u16(&mut self, section: &'static str) -> Result<u16> {
        Ok(u16::from_be_bytes(self.read_array::<2>(section)?))
    }

    fn read_u32(&mut self, section: &'static str) -> Result<u32> {
        Ok(u32::from_be_bytes(self.read_array::<4>(section)?))
    }

    fn read_i16(&mut self, section: &'static str) -> Result<i16> {
        Ok(i16::from_be_bytes(self.read_array::<2>(section)?))
    }

    fn read_i32(&mut self, section: &'static str) -> Result<i32> {
        Ok(i32::from_be_bytes(self.read_array::<4>(section)?))
    }

    fn read_array<const N: usize>(&mut self, section: &'static str) -> Result<[u8; N]> {
        let bytes = self.read_bytes(N, section)?;
        let mut array = [0_u8; N];
        array.copy_from_slice(bytes);
        Ok(array)
    }

    fn read_bytes(&mut self, len: usize, section: &'static str) -> Result<&'a [u8]> {
        let end = self.position.checked_add(len).ok_or_else(|| {
            self.format(
                FormatErrorKind::InvalidLength {
                    field: "streamer buffer cursor",
                    value: i64::MAX,
                },
                self.offset(),
            )
        })?;
        if end > self.bytes.len() {
            return Err(self.format(FormatErrorKind::Truncated { section }, self.offset()));
        }

        let bytes = &self.bytes[self.position..end];
        self.position = end;
        Ok(bytes)
    }

    fn relative_offset(&self) -> Result<u32> {
        u32::try_from(self.position).map_err(|_| {
            self.format(
                FormatErrorKind::InvalidOffset {
                    field: "streamer object offset",
                    value: u64::try_from(self.position).unwrap_or(u64::MAX),
                },
                self.offset(),
            )
        })
    }

    fn offset(&self) -> u64 {
        self.base_offset + u64::try_from(self.position).unwrap_or(u64::MAX)
    }

    fn format(&self, kind: FormatErrorKind, offset: u64) -> Error {
        Error::format(kind, ErrorContext::default().with_offset(offset))
    }
}

impl ReadObjectRefBackend for StreamerCursor<'_> {
    fn read_object_ref_u32(&mut self, section: &'static str) -> Result<u32> {
        self.read_u32(section)
    }

    fn read_object_ref_cstring(&mut self, section: &'static str) -> Result<String> {
        self.read_cstring(section)
    }

    fn read_object_ref_relative_offset(&self) -> Result<u32> {
        self.relative_offset()
    }

    fn read_object_ref_position(&self) -> usize {
        self.position
    }

    fn set_object_ref_position(&mut self, position: usize) {
        self.position = position;
    }

    fn read_object_ref_len(&self) -> usize {
        self.bytes.len()
    }

    fn object_ref_context(&self) -> ErrorContext {
        ErrorContext::default().with_offset(self.offset())
    }
}

fn build_tree_writer_streamer_info_payload() -> Vec<u8> {
    let objects = TREE_WRITER_STREAMERS
        .iter()
        .map(|info| {
            wrap_object_any_new_class(
                "TStreamerInfo",
                &encode_framed_object(&TStreamerInfoV9 { info }),
            )
        })
        .collect();

    encode_framed_object(&TListV5 {
        name: "TList",
        objects,
    })
}

fn collect_dynamic_streamer_info(
    objects: &[DynamicObject],
    user_registry: &StreamerRegistry,
) -> Result<Vec<OwnedStreamerInfoDef>> {
    let mut pending = objects
        .iter()
        .cloned()
        .map(|object| (object, false))
        .collect::<Vec<_>>();
    let mut infos = BTreeMap::<String, OwnedStreamerInfoDef>::new();

    while let Some((object, _include_tobject_base)) = pending.pop() {
        if infos.contains_key(object.class_name()) {
            continue;
        }

        let info = if let Some(schema) = user_registry.get_latest(object.class_name()) {
            validate_dynamic_object_against_schema(&object, schema, user_registry)?;
            owned_streamer_info_from_schema(schema)
        } else {
            let mut elements = Vec::new();
            for field in object.fields() {
                elements.push(dynamic_field_to_streamer_element(field)?);
            }

            OwnedStreamerInfoDef {
                class_name: object.class_name().to_owned(),
                class_version: 1,
                checksum: generated_streamer_checksum(
                    object.class_name(),
                    &elements,
                    &infos,
                    user_registry,
                ),
                elements,
            }
        };

        collect_nested_dynamic_objects(&mut pending, &object, false);
        infos.insert(object.class_name().to_owned(), info);
    }

    Ok(infos.into_values().collect())
}

fn generated_streamer_checksum(
    class_name: &str,
    elements: &[OwnedStreamerElementDef],
    generated_infos: &BTreeMap<String, OwnedStreamerInfoDef>,
    user_registry: &StreamerRegistry,
) -> u32 {
    let mut id = 0_u32;

    for byte in class_name.as_bytes() {
        id = id.wrapping_mul(3).wrapping_add(u32::from(*byte));
    }

    for element in elements {
        match element.kind {
            StreamerElementKind::Base { .. } => {
                for byte in element.name.as_bytes() {
                    id = id.wrapping_mul(3).wrapping_add(u32::from(*byte));
                }
                let base_checksum = generated_infos
                    .get(&element.name)
                    .map(|info| info.checksum)
                    .or_else(|| {
                        user_registry
                            .get_latest(&element.name)
                            .map(StreamerSchema::checksum)
                    })
                    .unwrap_or(0);
                id = id.wrapping_mul(3).wrapping_add(base_checksum);
            }
            StreamerElementKind::BasicPointer { .. } | StreamerElementKind::ObjectPointer => {}
            StreamerElementKind::BasicType
            | StreamerElementKind::Object
            | StreamerElementKind::ObjectAny
            | StreamerElementKind::String
            | StreamerElementKind::Stl { .. } => {
                for byte in element.name.as_bytes() {
                    id = id.wrapping_mul(3).wrapping_add(u32::from(*byte));
                }
                for byte in element.type_name.as_bytes() {
                    id = id.wrapping_mul(3).wrapping_add(u32::from(*byte));
                }
                if element.array_dim > 0 {
                    for dim in 0..usize::try_from(element.array_dim).unwrap_or(0).min(5) {
                        id = id
                            .wrapping_mul(3)
                            .wrapping_add(u32::try_from(element.max_index[dim]).unwrap_or(0));
                    }
                }
                if let Some((left, right)) = element.title.rsplit_once('[')
                    && let Some(inner) = right.strip_suffix(']')
                {
                    let _ = left;
                    for byte in inner.as_bytes() {
                        id = id.wrapping_mul(3).wrapping_add(u32::from(*byte));
                    }
                }
            }
        }
    }

    id
}

fn collect_nested_dynamic_objects(
    pending: &mut Vec<(DynamicObject, bool)>,
    object: &DynamicObject,
    include_tobject_base: bool,
) {
    for field in object.fields() {
        match field.value() {
            DynamicValue::Object(nested) => {
                pending.push(((**nested).clone(), include_tobject_base))
            }
            DynamicValue::Array(values) => {
                if let Some(DynamicValue::Object(nested)) = values.first() {
                    pending.push(((**nested).clone(), include_tobject_base));
                }
            }
            DynamicValue::Vector(values) => {
                if let Some(DynamicValue::Object(nested)) = values.first() {
                    pending.push(((**nested).clone(), include_tobject_base));
                }
            }
            DynamicValue::Map(entries) => {
                for (key, value) in entries {
                    if let DynamicValue::Object(nested) = key {
                        pending.push(((**nested).clone(), include_tobject_base));
                    }
                    if let DynamicValue::Object(nested) = value {
                        pending.push(((**nested).clone(), include_tobject_base));
                    }
                }
            }
            DynamicValue::Bool(_)
            | DynamicValue::Int8(_)
            | DynamicValue::UInt8(_)
            | DynamicValue::Int16(_)
            | DynamicValue::UInt16(_)
            | DynamicValue::Int32(_)
            | DynamicValue::UInt32(_)
            | DynamicValue::Int64(_)
            | DynamicValue::UInt64(_)
            | DynamicValue::Float32(_)
            | DynamicValue::Float64(_)
            | DynamicValue::String(_) => {}
        }
    }
}

fn streamer_element_schema_from_owned(element: OwnedStreamerElementDef) -> StreamerElementSchema {
    StreamerElementSchema::new(
        streamer_element_class_name(&element.kind).to_owned(),
        element.name,
        element.title,
        element.type_code,
        element.type_name,
        element.size,
        element.array_length,
        element.array_dim,
        element.max_index,
        streamer_element_schema_kind(element.kind),
    )
}

fn streamer_element_class_name(kind: &StreamerElementKind) -> &'static str {
    match kind {
        StreamerElementKind::Base { .. } => "TStreamerBase",
        StreamerElementKind::BasicType => "TStreamerBasicType",
        StreamerElementKind::BasicPointer { .. } => "TStreamerBasicPointer",
        StreamerElementKind::Object => "TStreamerObject",
        StreamerElementKind::ObjectAny => "TStreamerObjectAny",
        StreamerElementKind::ObjectPointer => "TStreamerObjectPointer",
        StreamerElementKind::String => "TStreamerString",
        StreamerElementKind::Stl { .. } => "TStreamerSTL",
    }
}

fn streamer_element_schema_kind(kind: StreamerElementKind) -> StreamerElementSchemaKind {
    match kind {
        StreamerElementKind::Base { base_version } => {
            StreamerElementSchemaKind::Base { base_version }
        }
        StreamerElementKind::BasicType => StreamerElementSchemaKind::BasicType,
        StreamerElementKind::BasicPointer {
            count_name,
            count_class,
            count_version,
        } => StreamerElementSchemaKind::BasicPointer {
            count_name: count_name.to_owned(),
            count_class: count_class.to_owned(),
            count_version,
        },
        StreamerElementKind::Object => StreamerElementSchemaKind::Object,
        StreamerElementKind::ObjectAny => StreamerElementSchemaKind::ObjectAny,
        StreamerElementKind::ObjectPointer => StreamerElementSchemaKind::ObjectPointer,
        StreamerElementKind::String => StreamerElementSchemaKind::String,
        StreamerElementKind::Stl { stl_type, c_type } => {
            StreamerElementSchemaKind::Stl { stl_type, c_type }
        }
    }
}

fn owned_streamer_info_from_schema(schema: &StreamerSchema) -> OwnedStreamerInfoDef {
    OwnedStreamerInfoDef {
        class_name: schema.class_name().to_owned(),
        class_version: schema.version(),
        checksum: schema.checksum(),
        elements: schema
            .elements()
            .iter()
            .map(owned_streamer_element_from_schema)
            .collect(),
    }
}

fn owned_streamer_element_from_schema(schema: &StreamerElementSchema) -> OwnedStreamerElementDef {
    let kind = match schema.kind() {
        StreamerElementSchemaKind::Base { base_version } => StreamerElementKind::Base {
            base_version: *base_version,
        },
        StreamerElementSchemaKind::BasicType => StreamerElementKind::BasicType,
        StreamerElementSchemaKind::BasicPointer {
            count_name: _,
            count_class: _,
            count_version: _,
        } => StreamerElementKind::BasicPointer {
            count_name: "",
            count_class: "",
            count_version: 0,
        },
        StreamerElementSchemaKind::Object => StreamerElementKind::Object,
        StreamerElementSchemaKind::ObjectAny => StreamerElementKind::ObjectAny,
        StreamerElementSchemaKind::ObjectPointer => StreamerElementKind::ObjectPointer,
        StreamerElementSchemaKind::String => StreamerElementKind::String,
        StreamerElementSchemaKind::Stl { stl_type, c_type } => StreamerElementKind::Stl {
            stl_type: *stl_type,
            c_type: *c_type,
        },
    };

    OwnedStreamerElementDef {
        kind,
        name: schema.name().to_owned(),
        title: schema.title().to_owned(),
        type_code: schema.type_code(),
        type_name: schema.type_name().to_owned(),
        size: schema.size(),
        array_length: schema.array_length(),
        array_dim: schema.array_dim(),
        max_index: *schema.max_index(),
    }
}

fn validate_dynamic_object_against_schema(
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
        let Some(SupportedStlCollection::Vector {
            item: SupportedStlItem::Object(item_class_name),
        }) = supported_stl_collection_type(element.type_name())
        else {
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
            if nested.class_name() != item_class_name {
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
    let Some(SupportedStlCollection::Map {
        key,
        value: item_value,
    }) = supported_stl_collection_type(element.type_name())
    else {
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
        if !dynamic_value_matches_stl_supported_item(entry_key, key) {
            return Err(dynamic_object_schema_error(
                object,
                format!(
                    "field `{}` key type does not match registered STL map schema `{}`",
                    field.name(),
                    element.type_name()
                ),
            ));
        }
        if !dynamic_value_matches_stl_supported_item(entry_value, item_value) {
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

fn dynamic_value_matches_stl_supported_item(
    value: &DynamicValue,
    item: SupportedStlItem<'_>,
) -> bool {
    match item {
        SupportedStlItem::Primitive(primitive) => {
            dynamic_value_matches_named_stl_item_type(value, primitive.type_name())
        }
        SupportedStlItem::String => dynamic_value_matches_named_stl_item_type(value, "TString"),
        SupportedStlItem::Object(class_name) => matches!(
            value,
            DynamicValue::Object(object) if object.class_name() == class_name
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

fn dynamic_field_to_streamer_element(field: &DynamicField) -> Result<OwnedStreamerElementDef> {
    let title = "";
    match field.value() {
        DynamicValue::Bool(_) => Ok(OwnedStreamerElementDef::basic(
            field.name(),
            title,
            18,
            "bool",
            1,
        )),
        DynamicValue::Int8(_) => Ok(OwnedStreamerElementDef::basic(
            field.name(),
            title,
            1,
            "char",
            1,
        )),
        DynamicValue::UInt8(_) => Ok(OwnedStreamerElementDef::basic(
            field.name(),
            title,
            11,
            "unsigned char",
            1,
        )),
        DynamicValue::Int16(_) => Ok(OwnedStreamerElementDef::basic(
            field.name(),
            title,
            2,
            "short",
            2,
        )),
        DynamicValue::UInt16(_) => Ok(OwnedStreamerElementDef::basic(
            field.name(),
            title,
            12,
            "unsigned short",
            2,
        )),
        DynamicValue::Int32(_) => Ok(OwnedStreamerElementDef::basic(
            field.name(),
            title,
            3,
            "int",
            4,
        )),
        DynamicValue::UInt32(_) => Ok(OwnedStreamerElementDef::basic(
            field.name(),
            title,
            13,
            "unsigned int",
            4,
        )),
        DynamicValue::Int64(_) => Ok(OwnedStreamerElementDef::basic(
            field.name(),
            title,
            16,
            "long long",
            8,
        )),
        DynamicValue::UInt64(_) => Ok(OwnedStreamerElementDef::basic(
            field.name(),
            title,
            17,
            "unsigned long long",
            8,
        )),
        DynamicValue::Float32(_) => Ok(OwnedStreamerElementDef::basic(
            field.name(),
            title,
            5,
            "float",
            4,
        )),
        DynamicValue::Float64(_) => Ok(OwnedStreamerElementDef::basic(
            field.name(),
            title,
            8,
            "double",
            8,
        )),
        DynamicValue::String(_) => Ok(OwnedStreamerElementDef::string(field.name(), title)),
        DynamicValue::Object(object) => Ok(OwnedStreamerElementDef::object(
            field.name(),
            title,
            61,
            object.class_name(),
            0,
        )),
        DynamicValue::Array(values) => dynamic_fixed_array_to_streamer_element(field, values),
        DynamicValue::Vector(values) => dynamic_vector_to_streamer_element(field, values),
        DynamicValue::Map(_) => Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing dynamic STL maps",
            },
            context: Box::new(ErrorContext::default().with_branch_path(field.name().to_owned())),
        }),
    }
}

fn dynamic_fixed_array_to_streamer_element(
    field: &DynamicField,
    values: &[DynamicValue],
) -> Result<OwnedStreamerElementDef> {
    let title = "";
    let Some(first) = values.first() else {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing empty dynamic arrays",
            },
            context: Box::new(ErrorContext::default().with_branch_path(field.name().to_owned())),
        });
    };

    if values
        .iter()
        .skip(1)
        .any(|value| std::mem::discriminant(value) != std::mem::discriminant(first))
    {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing heterogeneous dynamic arrays",
            },
            context: Box::new(ErrorContext::default().with_branch_path(field.name().to_owned())),
        });
    }

    match first {
        DynamicValue::Bool(_) => Ok(OwnedStreamerElementDef::fixed_basic_array(
            field.name(),
            title,
            38,
            "bool",
            1,
            values.len(),
        )),
        DynamicValue::Int8(_) => Ok(OwnedStreamerElementDef::fixed_basic_array(
            field.name(),
            title,
            21,
            "char",
            1,
            values.len(),
        )),
        DynamicValue::UInt8(_) => Ok(OwnedStreamerElementDef::fixed_basic_array(
            field.name(),
            title,
            31,
            "unsigned char",
            1,
            values.len(),
        )),
        DynamicValue::Int16(_) => Ok(OwnedStreamerElementDef::fixed_basic_array(
            field.name(),
            title,
            22,
            "short",
            2,
            values.len(),
        )),
        DynamicValue::UInt16(_) => Ok(OwnedStreamerElementDef::fixed_basic_array(
            field.name(),
            title,
            32,
            "unsigned short",
            2,
            values.len(),
        )),
        DynamicValue::Int32(_) => Ok(OwnedStreamerElementDef::fixed_basic_array(
            field.name(),
            title,
            23,
            "int",
            4,
            values.len(),
        )),
        DynamicValue::UInt32(_) => Ok(OwnedStreamerElementDef::fixed_basic_array(
            field.name(),
            title,
            33,
            "unsigned int",
            4,
            values.len(),
        )),
        DynamicValue::Int64(_) => Ok(OwnedStreamerElementDef::fixed_basic_array(
            field.name(),
            title,
            36,
            "long long",
            8,
            values.len(),
        )),
        DynamicValue::UInt64(_) => Ok(OwnedStreamerElementDef::fixed_basic_array(
            field.name(),
            title,
            37,
            "unsigned long long",
            8,
            values.len(),
        )),
        DynamicValue::Float32(_) => Ok(OwnedStreamerElementDef::fixed_basic_array(
            field.name(),
            title,
            25,
            "float",
            4,
            values.len(),
        )),
        DynamicValue::Float64(_) => Ok(OwnedStreamerElementDef::fixed_basic_array(
            field.name(),
            title,
            28,
            "double",
            8,
            values.len(),
        )),
        DynamicValue::String(_) | DynamicValue::Object(_) | DynamicValue::Array(_) => {
            Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "writing non-primitive dynamic arrays",
                },
                context: Box::new(
                    ErrorContext::default().with_branch_path(field.name().to_owned()),
                ),
            })
        }
        DynamicValue::Vector(_) => unreachable!("vectors are handled separately"),
        DynamicValue::Map(_) => Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing STL maps inside fixed arrays",
            },
            context: Box::new(ErrorContext::default().with_branch_path(field.name().to_owned())),
        }),
    }
}

fn dynamic_vector_to_streamer_element(
    field: &DynamicField,
    values: &[DynamicValue],
) -> Result<OwnedStreamerElementDef> {
    let title = "";
    let Some(first) = values.first() else {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing empty STL vectors",
            },
            context: Box::new(ErrorContext::default().with_branch_path(field.name().to_owned())),
        });
    };

    if values
        .iter()
        .skip(1)
        .any(|value| std::mem::discriminant(value) != std::mem::discriminant(first))
    {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing heterogeneous STL vectors",
            },
            context: Box::new(ErrorContext::default().with_branch_path(field.name().to_owned())),
        });
    }

    match first {
        DynamicValue::Object(object) => Ok(OwnedStreamerElementDef::stl(
            field.name(),
            title,
            500,
            &format!("vector<{}>", object.class_name()),
            24,
            1,
            61,
        )),
        DynamicValue::String(_) => Ok(OwnedStreamerElementDef::stl(
            field.name(),
            title,
            300,
            "vector<TString>",
            24,
            1,
            65,
        )),
        DynamicValue::Bool(_) => Ok(OwnedStreamerElementDef::stl(
            field.name(),
            title,
            300,
            "vector<bool>",
            24,
            1,
            18,
        )),
        DynamicValue::Int8(_) => Ok(OwnedStreamerElementDef::stl(
            field.name(),
            title,
            300,
            "vector<char>",
            24,
            1,
            1,
        )),
        DynamicValue::UInt8(_) => Ok(OwnedStreamerElementDef::stl(
            field.name(),
            title,
            300,
            "vector<unsigned char>",
            24,
            1,
            11,
        )),
        DynamicValue::Int16(_) => Ok(OwnedStreamerElementDef::stl(
            field.name(),
            title,
            300,
            "vector<short>",
            24,
            1,
            2,
        )),
        DynamicValue::UInt16(_) => Ok(OwnedStreamerElementDef::stl(
            field.name(),
            title,
            300,
            "vector<unsigned short>",
            24,
            1,
            12,
        )),
        DynamicValue::Int32(_) => Ok(OwnedStreamerElementDef::stl(
            field.name(),
            title,
            300,
            "vector<int>",
            24,
            1,
            3,
        )),
        DynamicValue::UInt32(_) => Ok(OwnedStreamerElementDef::stl(
            field.name(),
            title,
            300,
            "vector<unsigned int>",
            24,
            1,
            13,
        )),
        DynamicValue::Int64(_) => Ok(OwnedStreamerElementDef::stl(
            field.name(),
            title,
            300,
            "vector<long long>",
            24,
            1,
            16,
        )),
        DynamicValue::UInt64(_) => Ok(OwnedStreamerElementDef::stl(
            field.name(),
            title,
            300,
            "vector<unsigned long long>",
            24,
            1,
            17,
        )),
        DynamicValue::Float32(_) => Ok(OwnedStreamerElementDef::stl(
            field.name(),
            title,
            300,
            "vector<float>",
            24,
            1,
            5,
        )),
        DynamicValue::Float64(_) => Ok(OwnedStreamerElementDef::stl(
            field.name(),
            title,
            300,
            "vector<double>",
            24,
            1,
            8,
        )),
        DynamicValue::Array(_) => Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing non-primitive STL vectors",
            },
            context: Box::new(ErrorContext::default().with_branch_path(field.name().to_owned())),
        }),
        DynamicValue::Vector(_) => unreachable!("nested vectors are handled separately"),
        DynamicValue::Map(_) => Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing STL maps inside STL vectors",
            },
            context: Box::new(ErrorContext::default().with_branch_path(field.name().to_owned())),
        }),
    }
}

#[derive(Clone, Debug)]
struct OwnedStreamerInfoDef {
    class_name: String,
    class_version: i32,
    checksum: u32,
    elements: Vec<OwnedStreamerElementDef>,
}

#[derive(Clone, Debug)]
struct OwnedStreamerElementDef {
    kind: StreamerElementKind,
    name: String,
    title: String,
    type_code: i32,
    type_name: String,
    size: i32,
    array_length: i32,
    array_dim: i32,
    max_index: [i32; 5],
}

impl OwnedStreamerElementDef {
    fn base(name: &str, title: &str, size: i32, base_version: i32) -> Self {
        Self {
            kind: StreamerElementKind::Base { base_version },
            name: name.to_owned(),
            title: title.to_owned(),
            type_code: 0,
            type_name: "BASE".to_owned(),
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    fn basic(name: &str, title: &str, type_code: i32, type_name: &str, size: i32) -> Self {
        Self {
            kind: StreamerElementKind::BasicType,
            name: name.to_owned(),
            title: title.to_owned(),
            type_code,
            type_name: type_name.to_owned(),
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    fn string(name: &str, title: &str) -> Self {
        Self {
            kind: StreamerElementKind::String,
            name: name.to_owned(),
            title: title.to_owned(),
            type_code: 65,
            type_name: "TString".to_owned(),
            size: 24,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    fn object(name: &str, title: &str, type_code: i32, type_name: &str, size: i32) -> Self {
        Self {
            kind: StreamerElementKind::Object,
            name: name.to_owned(),
            title: title.to_owned(),
            type_code,
            type_name: type_name.to_owned(),
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    fn fixed_basic_array(
        name: &str,
        title: &str,
        type_code: i32,
        type_name: &str,
        item_size: i32,
        len: usize,
    ) -> Self {
        let array_length = i32::try_from(len).unwrap_or(i32::MAX);
        let size = item_size.saturating_mul(array_length);
        let mut max_index = [0; 5];
        max_index[0] = array_length;
        Self {
            kind: StreamerElementKind::BasicType,
            name: name.to_owned(),
            title: title.to_owned(),
            type_code,
            type_name: type_name.to_owned(),
            size,
            array_length,
            array_dim: 1,
            max_index,
        }
    }

    fn stl(
        name: &str,
        title: &str,
        type_code: i32,
        type_name: &str,
        size: i32,
        stl_type: i32,
        c_type: i32,
    ) -> Self {
        Self {
            kind: StreamerElementKind::Stl { stl_type, c_type },
            name: name.to_owned(),
            title: title.to_owned(),
            type_code,
            type_name: type_name.to_owned(),
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }
}

fn dynamic_streamer_base_element(name: &str, base_version: i32) -> OwnedStreamerElementDef {
    let title = if name == "TObject" {
        "Basic ROOT object"
    } else {
        ""
    };
    let size = if name == "TObject" { 12 } else { 0 };
    OwnedStreamerElementDef::base(name, title, size, base_version)
}

#[derive(Clone, Copy, Debug)]
enum StreamerElementKind {
    Base {
        base_version: i32,
    },
    BasicType,
    BasicPointer {
        count_name: &'static str,
        count_class: &'static str,
        count_version: i32,
    },
    Object,
    ObjectAny,
    ObjectPointer,
    String,
    Stl {
        stl_type: i32,
        c_type: i32,
    },
}

#[derive(Clone, Copy, Debug)]
struct CountLeafDef {
    name: &'static str,
    class_name: &'static str,
    version: i32,
}

#[derive(Clone, Copy, Debug)]
struct StreamerElementDef {
    kind: StreamerElementKind,
    name: &'static str,
    title: &'static str,
    type_code: i32,
    type_name: &'static str,
    size: i32,
    array_length: i32,
    array_dim: i32,
    max_index: [i32; 5],
}

impl StreamerElementDef {
    const fn base(
        name: &'static str,
        title: &'static str,
        type_code: i32,
        size: i32,
        base_version: i32,
    ) -> Self {
        Self {
            kind: StreamerElementKind::Base { base_version },
            name,
            title,
            type_code,
            type_name: "BASE",
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    const fn basic(
        name: &'static str,
        title: &'static str,
        type_code: i32,
        type_name: &'static str,
        size: i32,
    ) -> Self {
        Self {
            kind: StreamerElementKind::BasicType,
            name,
            title,
            type_code,
            type_name,
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    const fn basic_pointer(
        name: &'static str,
        title: &'static str,
        type_code: i32,
        type_name: &'static str,
        size: i32,
        count_leaf: CountLeafDef,
    ) -> Self {
        Self {
            kind: StreamerElementKind::BasicPointer {
                count_name: count_leaf.name,
                count_class: count_leaf.class_name,
                count_version: count_leaf.version,
            },
            name,
            title,
            type_code,
            type_name,
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    const fn object(
        name: &'static str,
        title: &'static str,
        type_code: i32,
        type_name: &'static str,
        size: i32,
    ) -> Self {
        Self {
            kind: StreamerElementKind::Object,
            name,
            title,
            type_code,
            type_name,
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    const fn object_any(
        name: &'static str,
        title: &'static str,
        type_name: &'static str,
        size: i32,
    ) -> Self {
        Self {
            kind: StreamerElementKind::ObjectAny,
            name,
            title,
            type_code: 62,
            type_name,
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    const fn object_pointer(
        name: &'static str,
        title: &'static str,
        type_name: &'static str,
        size: i32,
    ) -> Self {
        Self {
            kind: StreamerElementKind::ObjectPointer,
            name,
            title,
            type_code: 64,
            type_name,
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    const fn string(name: &'static str, title: &'static str) -> Self {
        Self {
            kind: StreamerElementKind::String,
            name,
            title,
            type_code: 65,
            type_name: "TString",
            size: 24,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    const fn stl(
        name: &'static str,
        title: &'static str,
        type_name: &'static str,
        size: i32,
        stl_type: i32,
        c_type: i32,
    ) -> Self {
        Self {
            kind: StreamerElementKind::Stl { stl_type, c_type },
            name,
            title,
            type_code: 300,
            type_name,
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct StreamerInfoDef {
    class_name: &'static str,
    class_version: i32,
    checksum: u32,
    elements: &'static [StreamerElementDef],
}

struct TListV5 {
    name: &'static str,
    objects: Vec<Vec<u8>>,
}

impl RootObjectCodec for TListV5 {
    const CLASS_NAME: &'static str = "TList";
    const VERSION: i16 = 5;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.write_u16(1);
        buffer.write_u32(0);
        buffer.write_u32(0);
        buffer.write_tstring(self.name.as_bytes());
        buffer.write_i32(i32::try_from(self.objects.len()).unwrap_or(i32::MAX));
        for object in &self.objects {
            buffer.extend_from_slice(object);
            buffer.push_u8(0);
        }
    }
}

struct TStreamerInfoV9<'a> {
    info: &'a StreamerInfoDef,
}

impl RootObjectCodec for TStreamerInfoV9<'_> {
    const CLASS_NAME: &'static str = "TStreamerInfo";
    const VERSION: i16 = 9;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TNamedV1::new(
            self.info.class_name,
            "",
        )));
        buffer.write_u32(self.info.checksum);
        buffer.write_i32(self.info.class_version);

        let elements = self
            .info
            .elements
            .iter()
            .map(encode_streamer_element)
            .collect();
        let array = encode_framed_object(&TObjArrayV3::new(elements));
        buffer.extend_from_slice(&wrap_object_any_new_class("TObjArray", &array));
    }
}

struct OwnedTStreamerInfoV9<'a> {
    info: &'a OwnedStreamerInfoDef,
}

impl RootObjectCodec for OwnedTStreamerInfoV9<'_> {
    const CLASS_NAME: &'static str = "TStreamerInfo";
    const VERSION: i16 = 9;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TNamedV1::new(
            &self.info.class_name,
            "",
        )));
        buffer.write_u32(self.info.checksum);
        buffer.write_i32(self.info.class_version);

        let elements = self
            .info
            .elements
            .iter()
            .map(encode_owned_streamer_element)
            .collect();
        let array = encode_framed_object(&TObjArrayV3::new(elements));
        buffer.extend_from_slice(&wrap_object_any_new_class("TObjArray", &array));
    }
}

struct TStreamerElementV4<'a> {
    element: &'a StreamerElementDef,
}

impl RootObjectCodec for TStreamerElementV4<'_> {
    const CLASS_NAME: &'static str = "TStreamerElement";
    const VERSION: i16 = 4;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TNamedV1::new(
            self.element.name,
            self.element.title,
        )));
        buffer.write_i32(self.element.type_code);
        buffer.write_i32(self.element.size);
        buffer.write_i32(self.element.array_length);
        buffer.write_i32(self.element.array_dim);
        for index in self.element.max_index {
            buffer.write_i32(index);
        }
        buffer.write_tstring(self.element.type_name.as_bytes());
    }
}

struct OwnedTStreamerElementV4<'a> {
    element: &'a OwnedStreamerElementDef,
}

impl RootObjectCodec for OwnedTStreamerElementV4<'_> {
    const CLASS_NAME: &'static str = "TStreamerElement";
    const VERSION: i16 = 4;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TNamedV1::new(
            &self.element.name,
            &self.element.title,
        )));
        buffer.write_i32(self.element.type_code);
        buffer.write_i32(self.element.size);
        buffer.write_i32(self.element.array_length);
        buffer.write_i32(self.element.array_dim);
        for index in self.element.max_index {
            buffer.write_i32(index);
        }
        buffer.write_tstring(self.element.type_name.as_bytes());
    }
}

struct TStreamerBaseV3<'a> {
    element: &'a StreamerElementDef,
    base_version: i32,
}

struct OwnedTStreamerBaseV3<'a> {
    element: &'a OwnedStreamerElementDef,
    base_version: i32,
}

impl RootObjectCodec for OwnedTStreamerBaseV3<'_> {
    const CLASS_NAME: &'static str = "TStreamerBase";
    const VERSION: i16 = 3;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&OwnedTStreamerElementV4 {
            element: self.element,
        }));
        buffer.write_i32(self.base_version);
    }
}

impl RootObjectCodec for TStreamerBaseV3<'_> {
    const CLASS_NAME: &'static str = "TStreamerBase";
    const VERSION: i16 = 3;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
        buffer.write_i32(self.base_version);
    }
}

struct TStreamerBasicTypeV2<'a> {
    element: &'a StreamerElementDef,
}

struct OwnedTStreamerBasicTypeV2<'a> {
    element: &'a OwnedStreamerElementDef,
}

impl RootObjectCodec for OwnedTStreamerBasicTypeV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerBasicType";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&OwnedTStreamerElementV4 {
            element: self.element,
        }));
    }
}

impl RootObjectCodec for TStreamerBasicTypeV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerBasicType";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
    }
}

struct TStreamerBasicPointerV2<'a> {
    element: &'a StreamerElementDef,
    count_name: &'static str,
    count_class: &'static str,
    count_version: i32,
}

struct OwnedTStreamerBasicPointerV2<'a> {
    element: &'a OwnedStreamerElementDef,
    count_name: &'static str,
    count_class: &'static str,
    count_version: i32,
}

impl RootObjectCodec for OwnedTStreamerBasicPointerV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerBasicPointer";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&OwnedTStreamerElementV4 {
            element: self.element,
        }));
        buffer.write_i32(self.count_version);
        buffer.write_tstring(self.count_name.as_bytes());
        buffer.write_tstring(self.count_class.as_bytes());
    }
}

impl RootObjectCodec for TStreamerBasicPointerV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerBasicPointer";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
        buffer.write_i32(self.count_version);
        buffer.write_tstring(self.count_name.as_bytes());
        buffer.write_tstring(self.count_class.as_bytes());
    }
}

struct TStreamerObjectV2<'a> {
    element: &'a StreamerElementDef,
}

struct OwnedTStreamerObjectV2<'a> {
    element: &'a OwnedStreamerElementDef,
}

impl RootObjectCodec for OwnedTStreamerObjectV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerObject";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&OwnedTStreamerElementV4 {
            element: self.element,
        }));
    }
}

impl RootObjectCodec for TStreamerObjectV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerObject";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
    }
}

struct TStreamerObjectAnyV2<'a> {
    element: &'a StreamerElementDef,
}

struct OwnedTStreamerObjectAnyV2<'a> {
    element: &'a OwnedStreamerElementDef,
}

impl RootObjectCodec for OwnedTStreamerObjectAnyV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerObjectAny";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&OwnedTStreamerElementV4 {
            element: self.element,
        }));
    }
}

impl RootObjectCodec for TStreamerObjectAnyV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerObjectAny";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
    }
}

struct TStreamerObjectPointerV2<'a> {
    element: &'a StreamerElementDef,
}

struct OwnedTStreamerObjectPointerV2<'a> {
    element: &'a OwnedStreamerElementDef,
}

impl RootObjectCodec for OwnedTStreamerObjectPointerV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerObjectPointer";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&OwnedTStreamerElementV4 {
            element: self.element,
        }));
    }
}

impl RootObjectCodec for TStreamerObjectPointerV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerObjectPointer";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
    }
}

struct TStreamerStringV2<'a> {
    element: &'a StreamerElementDef,
}

struct OwnedTStreamerStringV2<'a> {
    element: &'a OwnedStreamerElementDef,
}

impl RootObjectCodec for OwnedTStreamerStringV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerString";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&OwnedTStreamerElementV4 {
            element: self.element,
        }));
    }
}

impl RootObjectCodec for TStreamerStringV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerString";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
    }
}

struct TStreamerStlV3<'a> {
    element: &'a StreamerElementDef,
    stl_type: i32,
    c_type: i32,
}

struct OwnedTStreamerStlV3<'a> {
    element: &'a OwnedStreamerElementDef,
    stl_type: i32,
    c_type: i32,
}

impl RootObjectCodec for OwnedTStreamerStlV3<'_> {
    const CLASS_NAME: &'static str = "TStreamerSTL";
    const VERSION: i16 = 3;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&OwnedTStreamerElementV4 {
            element: self.element,
        }));
        buffer.write_i32(self.stl_type);
        buffer.write_i32(self.c_type);
    }
}

impl RootObjectCodec for TStreamerStlV3<'_> {
    const CLASS_NAME: &'static str = "TStreamerSTL";
    const VERSION: i16 = 3;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
        buffer.write_i32(self.stl_type);
        buffer.write_i32(self.c_type);
    }
}

fn encode_streamer_element(element: &StreamerElementDef) -> Vec<u8> {
    match element.kind {
        StreamerElementKind::Base { base_version } => wrap_object_any_new_class(
            "TStreamerBase",
            &encode_framed_object(&TStreamerBaseV3 {
                element,
                base_version,
            }),
        ),
        StreamerElementKind::BasicType => wrap_object_any_new_class(
            "TStreamerBasicType",
            &encode_framed_object(&TStreamerBasicTypeV2 { element }),
        ),
        StreamerElementKind::BasicPointer {
            count_name,
            count_class,
            count_version,
        } => wrap_object_any_new_class(
            "TStreamerBasicPointer",
            &encode_framed_object(&TStreamerBasicPointerV2 {
                element,
                count_name,
                count_class,
                count_version,
            }),
        ),
        StreamerElementKind::Object => wrap_object_any_new_class(
            "TStreamerObject",
            &encode_framed_object(&TStreamerObjectV2 { element }),
        ),
        StreamerElementKind::ObjectAny => wrap_object_any_new_class(
            "TStreamerObjectAny",
            &encode_framed_object(&TStreamerObjectAnyV2 { element }),
        ),
        StreamerElementKind::ObjectPointer => wrap_object_any_new_class(
            "TStreamerObjectPointer",
            &encode_framed_object(&TStreamerObjectPointerV2 { element }),
        ),
        StreamerElementKind::String => wrap_object_any_new_class(
            "TStreamerString",
            &encode_framed_object(&TStreamerStringV2 { element }),
        ),
        StreamerElementKind::Stl { stl_type, c_type } => wrap_object_any_new_class(
            "TStreamerSTL",
            &encode_framed_object(&TStreamerStlV3 {
                element,
                stl_type,
                c_type,
            }),
        ),
    }
}

fn encode_owned_streamer_element(element: &OwnedStreamerElementDef) -> Vec<u8> {
    match element.kind {
        StreamerElementKind::Base { base_version } => wrap_object_any_new_class(
            "TStreamerBase",
            &encode_framed_object(&OwnedTStreamerBaseV3 {
                element,
                base_version,
            }),
        ),
        StreamerElementKind::BasicType => wrap_object_any_new_class(
            "TStreamerBasicType",
            &encode_framed_object(&OwnedTStreamerBasicTypeV2 { element }),
        ),
        StreamerElementKind::BasicPointer {
            count_name,
            count_class,
            count_version,
        } => wrap_object_any_new_class(
            "TStreamerBasicPointer",
            &encode_framed_object(&OwnedTStreamerBasicPointerV2 {
                element,
                count_name,
                count_class,
                count_version,
            }),
        ),
        StreamerElementKind::Object => wrap_object_any_new_class(
            "TStreamerObject",
            &encode_framed_object(&OwnedTStreamerObjectV2 { element }),
        ),
        StreamerElementKind::ObjectAny => wrap_object_any_new_class(
            "TStreamerObjectAny",
            &encode_framed_object(&OwnedTStreamerObjectAnyV2 { element }),
        ),
        StreamerElementKind::ObjectPointer => wrap_object_any_new_class(
            "TStreamerObjectPointer",
            &encode_framed_object(&OwnedTStreamerObjectPointerV2 { element }),
        ),
        StreamerElementKind::String => wrap_object_any_new_class(
            "TStreamerString",
            &encode_framed_object(&OwnedTStreamerStringV2 { element }),
        ),
        StreamerElementKind::Stl { stl_type, c_type } => wrap_object_any_new_class(
            "TStreamerSTL",
            &encode_framed_object(&OwnedTStreamerStlV3 {
                element,
                stl_type,
                c_type,
            }),
        ),
    }
}

const TTREE_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TNamed",
        "The basis for a named object (name, title)",
        67,
        64,
        1,
    ),
    StreamerElementDef::base("TAttLine", "Line attributes", 0, 16, 2),
    StreamerElementDef::base("TAttFill", "Fill area attributes", 0, 16, 2),
    StreamerElementDef::base("TAttMarker", "Marker attributes", 0, 16, 3),
    StreamerElementDef::basic("fEntries", "Number of entries", 16, "Long64_t", 8),
    StreamerElementDef::basic(
        "fTotBytes",
        "Total number of bytes in all branches before compression",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fZipBytes",
        "Total number of bytes in all branches after compression",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fSavedBytes",
        "Number of autosaved bytes",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fFlushedBytes",
        "Number of auto-flushed bytes",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fWeight",
        "Tree weight (see TTree::SetWeight)",
        8,
        "double",
        8,
    ),
    StreamerElementDef::basic(
        "fTimerInterval",
        "Timer interval in milliseconds",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic(
        "fScanField",
        "Number of runs before prompting in Scan",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic("fUpdate", "Update frequency for EntryLoop", 3, "int", 4),
    StreamerElementDef::basic(
        "fDefaultEntryOffsetLen",
        "Initial Length of fEntryOffset table in the basket buffers",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic(
        "fNClusterRange",
        "Number of Cluster range in addition to the one defined by 'AutoFlush'",
        6,
        "int",
        4,
    ),
    StreamerElementDef::basic(
        "fMaxEntries",
        "Maximum number of entries in case of circular buffers",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fMaxEntryLoop",
        "Maximum number of entries to process",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fMaxVirtualSize",
        "Maximum total size of buffers kept in memory",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fAutoSave",
        "Autosave tree when fAutoSave entries written or -fAutoSave (compressed) bytes produced",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fAutoFlush",
        "Auto-flush tree when fAutoFlush entries written or -fAutoFlush (compressed) bytes produced",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fEstimate",
        "Number of entries to estimate histogram limits",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic_pointer(
        "fClusterRangeEnd",
        "[fNClusterRange] Last entry of a cluster range.",
        56,
        "Long64_t*",
        8,
        CountLeafDef {
            name: "fNClusterRange",
            class_name: "TTree",
            version: 20,
        },
    ),
    StreamerElementDef::basic_pointer(
        "fClusterSize",
        "[fNClusterRange] Number of entries in each cluster for a given range.",
        56,
        "Long64_t*",
        8,
        CountLeafDef {
            name: "fNClusterRange",
            class_name: "TTree",
            version: 20,
        },
    ),
    StreamerElementDef::object_any(
        "fIOFeatures",
        "IO features to define for newly-written baskets and branches.",
        "ROOT::TIOFeatures",
        1,
    ),
    StreamerElementDef::object("fBranches", "List of Branches", 61, "TObjArray", 64),
    StreamerElementDef::object(
        "fLeaves",
        "Direct pointers to individual branch leaves",
        61,
        "TObjArray",
        64,
    ),
    StreamerElementDef::object_pointer(
        "fAliases",
        "List of aliases for expressions based on the tree branches.",
        "TList*",
        8,
    ),
    StreamerElementDef::object_any("fIndexValues", "Sorted index values", "TArrayD", 24),
    StreamerElementDef::object_any("fIndex", "Index of sorted values", "TArrayI", 24),
    StreamerElementDef::object_pointer(
        "fTreeIndex",
        "Pointer to the tree Index (if any)",
        "TVirtualIndex*",
        8,
    ),
    StreamerElementDef::object_pointer(
        "fFriends",
        "pointer to list of friend elements",
        "TList*",
        8,
    ),
    StreamerElementDef::object_pointer(
        "fUserInfo",
        "pointer to a list of user objects associated to this Tree",
        "TList*",
        8,
    ),
    StreamerElementDef::object_pointer(
        "fBranchRef",
        "Branch supporting the TRefTable (if any)",
        "TBranchRef*",
        8,
    ),
];

const TNAMED_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base("TObject", "Basic ROOT object", 66, 16, 1),
    StreamerElementDef::string("fName", "object identifier"),
    StreamerElementDef::string("fTitle", "object title"),
];

const TOBJECT_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::basic(
        "fUniqueID",
        "object unique identifier",
        13,
        "unsigned int",
        4,
    ),
    StreamerElementDef::basic("fBits", "bit field status word", 15, "unsigned int", 4),
];

const TATTLINE_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::basic("fLineColor", "Line color", 2, "short", 2),
    StreamerElementDef::basic("fLineStyle", "Line style", 2, "short", 2),
    StreamerElementDef::basic("fLineWidth", "Line width", 2, "short", 2),
];

const TATTFILL_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::basic("fFillColor", "Fill area color", 2, "short", 2),
    StreamerElementDef::basic("fFillStyle", "Fill area style", 2, "short", 2),
];

const TATTMARKER_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::basic("fMarkerColor", "Marker color", 2, "short", 2),
    StreamerElementDef::basic("fMarkerStyle", "Marker style", 2, "short", 2),
    StreamerElementDef::basic("fMarkerSize", "Marker size", 5, "float", 4),
];

const TIOFEATURES_ELEMENTS: &[StreamerElementDef] = &[StreamerElementDef::basic(
    "fIOBits",
    "",
    11,
    "unsigned char",
    1,
)];

const TBRANCH_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TNamed",
        "The basis for a named object (name, title)",
        67,
        64,
        1,
    ),
    StreamerElementDef::base("TAttFill", "Fill area attributes", 0, 16, 2),
    StreamerElementDef::basic("fCompress", "Compression level and algorithm", 3, "int", 4),
    StreamerElementDef::basic("fBasketSize", "Initial Size of  Basket Buffer", 3, "int", 4),
    StreamerElementDef::basic(
        "fEntryOffsetLen",
        "Initial Length of fEntryOffset table in the basket buffers",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic("fWriteBasket", "Last basket number written", 3, "int", 4),
    StreamerElementDef::basic(
        "fEntryNumber",
        "Current entry number (last one filled in this branch)",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::object_any(
        "fIOFeatures",
        "IO features for newly-created baskets.",
        "ROOT::TIOFeatures",
        1,
    ),
    StreamerElementDef::basic("fOffset", "Offset of this branch", 3, "int", 4),
    StreamerElementDef::basic(
        "fMaxBaskets",
        "Maximum number of Baskets so far",
        6,
        "int",
        4,
    ),
    StreamerElementDef::basic("fSplitLevel", "Branch split level", 3, "int", 4),
    StreamerElementDef::basic("fEntries", "Number of entries", 16, "Long64_t", 8),
    StreamerElementDef::basic(
        "fFirstEntry",
        "Number of the first entry in this branch",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fTotBytes",
        "Total number of bytes in all leaves before compression",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fZipBytes",
        "Total number of bytes in all leaves after compression",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::object(
        "fBranches",
        "-> List of Branches of this branch",
        61,
        "TObjArray",
        64,
    ),
    StreamerElementDef::object(
        "fLeaves",
        "-> List of leaves of this branch",
        61,
        "TObjArray",
        64,
    ),
    StreamerElementDef::object(
        "fBaskets",
        "-> List of baskets of this branch",
        61,
        "TObjArray",
        64,
    ),
    StreamerElementDef::basic_pointer(
        "fBasketBytes",
        "[fMaxBaskets] Length of baskets on file",
        43,
        "int*",
        8,
        CountLeafDef {
            name: "fMaxBaskets",
            class_name: "TBranch",
            version: 13,
        },
    ),
    StreamerElementDef::basic_pointer(
        "fBasketEntry",
        "[fMaxBaskets] Table of first entry in each basket",
        56,
        "Long64_t*",
        8,
        CountLeafDef {
            name: "fMaxBaskets",
            class_name: "TBranch",
            version: 13,
        },
    ),
    StreamerElementDef::basic_pointer(
        "fBasketSeek",
        "[fMaxBaskets] Addresses of baskets on file",
        56,
        "Long64_t*",
        8,
        CountLeafDef {
            name: "fMaxBaskets",
            class_name: "TBranch",
            version: 13,
        },
    ),
    StreamerElementDef::string(
        "fFileName",
        "Name of file where buffers are stored (\"\" if in same file as Tree header)",
    ),
];

const TLEAF_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TNamed",
        "The basis for a named object (name, title)",
        67,
        64,
        1,
    ),
    StreamerElementDef::basic(
        "fLen",
        "Number of fixed length elements in the leaf's data.",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic(
        "fLenType",
        "Number of bytes for this data type",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic(
        "fOffset",
        "Offset in ClonesArray object (if one)",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic(
        "fIsRange",
        "(=true if leaf has a range, false otherwise).  This is equivalent to being a 'leafcount'.  For a TLeafElement the range information is actually store in the TBranchElement.",
        18,
        "bool",
        1,
    ),
    StreamerElementDef::basic(
        "fIsUnsigned",
        "(=true if unsigned, false otherwise)",
        18,
        "bool",
        1,
    ),
    StreamerElementDef::object_pointer(
        "fLeafCount",
        "Pointer to Leaf count if variable length (we do not own the counter)",
        "TLeaf*",
        8,
    ),
];

const TLEAF_B_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TLeaf",
        "Leaf: description of a Branch data type",
        0,
        112,
        2,
    ),
    StreamerElementDef::basic(
        "fMinimum",
        "Minimum value if leaf range is specified",
        1,
        "char",
        1,
    ),
    StreamerElementDef::basic(
        "fMaximum",
        "Minimum value if leaf range is specified",
        1,
        "char",
        1,
    ),
];

const TLEAF_S_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TLeaf",
        "Leaf: description of a Branch data type",
        0,
        112,
        2,
    ),
    StreamerElementDef::basic(
        "fMinimum",
        "Minimum value if leaf range is specified",
        2,
        "short",
        2,
    ),
    StreamerElementDef::basic(
        "fMaximum",
        "Minimum value if leaf range is specified",
        2,
        "short",
        2,
    ),
];

const TLEAF_I_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TLeaf",
        "Leaf: description of a Branch data type",
        0,
        112,
        2,
    ),
    StreamerElementDef::basic(
        "fMinimum",
        "Minimum value if leaf range is specified",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic(
        "fMaximum",
        "Minimum value if leaf range is specified",
        3,
        "int",
        4,
    ),
];

const TLEAF_L_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TLeaf",
        "Leaf: description of a Branch data type",
        0,
        112,
        2,
    ),
    StreamerElementDef::basic(
        "fMinimum",
        "Minimum value if leaf range is specified",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fMaximum",
        "Minimum value if leaf range is specified",
        16,
        "Long64_t",
        8,
    ),
];

const TLEAF_O_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TLeaf",
        "Leaf: description of a Branch data type",
        0,
        112,
        2,
    ),
    StreamerElementDef::basic(
        "fMinimum",
        "Minimum value if leaf range is specified",
        18,
        "bool",
        1,
    ),
    StreamerElementDef::basic(
        "fMaximum",
        "Minimum value if leaf range is specified",
        18,
        "bool",
        1,
    ),
];

const TLEAF_F_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TLeaf",
        "Leaf: description of a Branch data type",
        0,
        112,
        2,
    ),
    StreamerElementDef::basic(
        "fMinimum",
        "Minimum value if leaf range is specified",
        5,
        "float",
        4,
    ),
    StreamerElementDef::basic(
        "fMaximum",
        "Minimum value if leaf range is specified",
        5,
        "float",
        4,
    ),
];

const TLEAF_D_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TLeaf",
        "Leaf: description of a Branch data type",
        0,
        112,
        2,
    ),
    StreamerElementDef::basic(
        "fMinimum",
        "Minimum value if leaf range is specified",
        8,
        "double",
        8,
    ),
    StreamerElementDef::basic(
        "fMaximum",
        "Minimum value if leaf range is specified",
        8,
        "double",
        8,
    ),
];

const TLIST_ELEMENTS: &[StreamerElementDef] = &[StreamerElementDef::base(
    "TSeqCollection",
    "Sequenceable collection ABC",
    0,
    48,
    0,
)];

const TSEQ_COLLECTION_ELEMENTS: &[StreamerElementDef] = &[StreamerElementDef::base(
    "TCollection",
    "Collection abstract base class",
    0,
    48,
    3,
)];

const TCOLLECTION_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base("TObject", "Basic ROOT object", 66, 16, 1),
    StreamerElementDef::string("fName", "name of the collection"),
    StreamerElementDef::basic("fSize", "number of elements in collection", 3, "int", 4),
];

const TBRANCH_REF_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base("TBranch", "Branch descriptor", 0, 600, 13),
    StreamerElementDef::object_pointer("fRefTable", "pointer to the TRefTable", "TRefTable*", 8),
];

const TREF_TABLE_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base("TObject", "Basic ROOT object", 66, 16, 1),
    StreamerElementDef::basic("fSize", "dummy for backward compatibility", 3, "int", 4),
    StreamerElementDef::object_pointer(
        "fParents",
        "array of Parent objects  (eg TTree branch) holding the referenced objects",
        "TObjArray*",
        8,
    ),
    StreamerElementDef::object_pointer("fOwner", "Object owning this TRefTable", "TObject*", 8),
    StreamerElementDef::stl(
        "fProcessGUIDs",
        "UUIDs of TProcessIDs used in fParentIDs",
        "vector<string>",
        24,
        1,
        61,
    ),
];

const TOBJ_ARRAY_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base("TSeqCollection", "Sequenceable collection ABC", 0, 48, 0),
    StreamerElementDef::basic("fLowerBound", "Lower bound of the array", 3, "int", 4),
    StreamerElementDef::basic(
        "fLast",
        "Last element in array containing an object",
        3,
        "int",
        4,
    ),
];

const TREE_WRITER_STREAMERS: &[StreamerInfoDef] = &[
    StreamerInfoDef {
        class_name: "TTree",
        class_version: 20,
        checksum: 1_919_213_695,
        elements: TTREE_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TNamed",
        class_version: 1,
        checksum: 3_753_331_260,
        elements: TNAMED_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TObject",
        class_version: 1,
        checksum: 2_417_737_773,
        elements: TOBJECT_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TAttLine",
        class_version: 2,
        checksum: 2_483_504_457,
        elements: TATTLINE_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TAttFill",
        class_version: 2,
        checksum: 4_292_422_290,
        elements: TATTFILL_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TAttMarker",
        class_version: 3,
        checksum: 689_802_220,
        elements: TATTMARKER_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "ROOT::TIOFeatures",
        class_version: 7,
        checksum: 446_770_960,
        elements: TIOFEATURES_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TBranch",
        class_version: 13,
        checksum: 278_366_892,
        elements: TBRANCH_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeafB",
        class_version: 1,
        checksum: 253_643_614,
        elements: TLEAF_B_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeafS",
        class_version: 1,
        checksum: 353_169_103,
        elements: TLEAF_S_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeafI",
        class_version: 1,
        checksum: 2_120_920_601,
        elements: TLEAF_I_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeafL",
        class_version: 1,
        checksum: 3_727_820_898,
        elements: TLEAF_L_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeafO",
        class_version: 1,
        checksum: 44_976_339,
        elements: TLEAF_O_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeafF",
        class_version: 1,
        checksum: 987_602_290,
        elements: TLEAF_F_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeafD",
        class_version: 1,
        checksum: 294_553_462,
        elements: TLEAF_D_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeaf",
        class_version: 2,
        checksum: 1_830_715_730,
        elements: TLEAF_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TList",
        class_version: 5,
        checksum: 1_774_568_379,
        elements: TLIST_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TSeqCollection",
        class_version: 0,
        checksum: 4_234_951_622,
        elements: TSEQ_COLLECTION_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TCollection",
        class_version: 3,
        checksum: 1_474_546_588,
        elements: TCOLLECTION_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TString",
        class_version: 2,
        checksum: 95_257,
        elements: &[],
    },
    StreamerInfoDef {
        class_name: "TBranchRef",
        class_version: 1,
        checksum: 593_540_093,
        elements: TBRANCH_REF_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TRefTable",
        class_version: 3,
        checksum: 2_357_812_101,
        elements: TREF_TABLE_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TObjArray",
        class_version: 3,
        checksum: 2_845_730_130,
        elements: TOBJ_ARRAY_ELEMENTS,
    },
];
