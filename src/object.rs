use crate::directory::Directory;
use crate::dynamic::{DynamicClonesArrayData, DynamicObject, decode_dynamic_clones_array};
use crate::root_object::{
    ClonesArrayObject, CollectionObject, ListObject, MapObject, ObjArrayObject, ObjStringObject,
};
use crate::tree::Tree;
use crate::{Error, ErrorContext, FormatErrorKind, Result};

const BYTE_COUNT_MASK: u32 = 0x4000_0000;
const CLASS_MASK: u32 = 0x8000_0000;
const NEW_CLASS_TAG: u32 = 0xffff_ffff;
const OBJECT_REFERENCED_BIT: u32 = 1 << 4;
const MAP_OFFSET: u32 = 2;

/// Decoded ROOT object.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Object {
    /// Decoded `TNamed`.
    Named(NamedObject),
    /// Decoded `TDirectoryFile`.
    Directory(Directory),
    /// Decoded `TTree`.
    Tree(Tree),
    /// Decoded `TObjString`.
    ObjString(ObjStringObject),
    /// Decoded `TObjArray`.
    ObjArray(ObjArrayObject),
    /// Decoded `TClonesArray`.
    ClonesArray(ClonesArrayObject),
    /// Decoded `TList`.
    List(ListObject),
    /// Decoded `TMap`.
    Map(MapObject),
    /// Dynamically decoded object described by `TStreamerInfo`.
    Dynamic(DynamicObject),
}

impl Object {
    /// Returns the ROOT class name of the decoded object.
    #[must_use]
    pub fn class_name(&self) -> &str {
        match self {
            Self::Named(_) => "TNamed",
            Self::Directory(_) => "TDirectoryFile",
            Self::Tree(_) => "TTree",
            Self::ObjString(_) => "TObjString",
            Self::ObjArray(_) => "TObjArray",
            Self::ClonesArray(_) => "TClonesArray",
            Self::List(_) => "TList",
            Self::Map(_) => "TMap",
            Self::Dynamic(object) => object.class_name(),
        }
    }

    /// Returns the decoded object name.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Named(named) => named.name(),
            Self::Directory(directory) => directory.name(),
            Self::Tree(tree) => tree.name(),
            Self::ObjString(object) => object.name(),
            Self::ObjArray(object) => object.name(),
            Self::ClonesArray(object) => object.name(),
            Self::List(object) => object.name(),
            Self::Map(object) => object.name(),
            Self::Dynamic(object) => object.name(),
        }
    }

    /// Returns the decoded object title.
    #[must_use]
    pub fn title(&self) -> &str {
        match self {
            Self::Named(named) => named.title(),
            Self::Directory(directory) => directory.title(),
            Self::Tree(tree) => tree.title(),
            Self::ObjString(object) => object.title(),
            Self::ObjArray(object) => object.title(),
            Self::ClonesArray(object) => object.title(),
            Self::List(object) => object.title(),
            Self::Map(object) => object.title(),
            Self::Dynamic(object) => object.title(),
        }
    }

    /// Returns the decoded `TNamed` view when the object is a `TNamed`.
    #[must_use]
    pub fn as_named(&self) -> Option<&NamedObject> {
        match self {
            Self::Named(named) => Some(named),
            Self::Directory(_)
            | Self::Tree(_)
            | Self::ObjString(_)
            | Self::ObjArray(_)
            | Self::ClonesArray(_)
            | Self::List(_)
            | Self::Map(_)
            | Self::Dynamic(_) => None,
        }
    }

    /// Returns the decoded `TDirectoryFile` view when the object is a directory.
    #[must_use]
    pub fn as_directory(&self) -> Option<&Directory> {
        match self {
            Self::Named(_)
            | Self::Tree(_)
            | Self::ObjString(_)
            | Self::ObjArray(_)
            | Self::ClonesArray(_)
            | Self::List(_)
            | Self::Map(_)
            | Self::Dynamic(_) => None,
            Self::Directory(directory) => Some(directory),
        }
    }

    /// Returns the decoded `TTree` view when the object is a `TTree`.
    #[must_use]
    pub fn as_tree(&self) -> Option<&Tree> {
        match self {
            Self::Named(_)
            | Self::Directory(_)
            | Self::ObjString(_)
            | Self::ObjArray(_)
            | Self::ClonesArray(_)
            | Self::List(_)
            | Self::Map(_)
            | Self::Dynamic(_) => None,
            Self::Tree(tree) => Some(tree),
        }
    }

    /// Returns the dynamically decoded view when the object is schema-driven.
    #[must_use]
    pub fn as_dynamic(&self) -> Option<&DynamicObject> {
        match self {
            Self::Named(_)
            | Self::Directory(_)
            | Self::Tree(_)
            | Self::ObjString(_)
            | Self::ObjArray(_)
            | Self::ClonesArray(_)
            | Self::List(_)
            | Self::Map(_) => None,
            Self::Dynamic(object) => Some(object),
        }
    }

    /// Returns the decoded `TObjString` view when the object is a `TObjString`.
    #[must_use]
    pub fn as_obj_string(&self) -> Option<&ObjStringObject> {
        match self {
            Self::ObjString(object) => Some(object),
            Self::Named(_)
            | Self::Directory(_)
            | Self::Tree(_)
            | Self::ObjArray(_)
            | Self::ClonesArray(_)
            | Self::List(_)
            | Self::Map(_)
            | Self::Dynamic(_) => None,
        }
    }

    /// Returns the decoded `TObjArray` view when the object is a `TObjArray`.
    #[must_use]
    pub fn as_obj_array(&self) -> Option<&ObjArrayObject> {
        match self {
            Self::ObjArray(object) => Some(object),
            Self::Named(_)
            | Self::Directory(_)
            | Self::Tree(_)
            | Self::ObjString(_)
            | Self::ClonesArray(_)
            | Self::List(_)
            | Self::Map(_)
            | Self::Dynamic(_) => None,
        }
    }

    /// Returns the decoded `TClonesArray` view when the object is a `TClonesArray`.
    #[must_use]
    pub fn as_clones_array(&self) -> Option<&ClonesArrayObject> {
        match self {
            Self::ClonesArray(object) => Some(object),
            Self::Named(_)
            | Self::Directory(_)
            | Self::Tree(_)
            | Self::ObjString(_)
            | Self::ObjArray(_)
            | Self::List(_)
            | Self::Map(_)
            | Self::Dynamic(_) => None,
        }
    }

    /// Returns the decoded `TList` view when the object is a `TList`.
    #[must_use]
    pub fn as_list(&self) -> Option<&ListObject> {
        match self {
            Self::List(object) => Some(object),
            Self::Named(_)
            | Self::Directory(_)
            | Self::Tree(_)
            | Self::ObjString(_)
            | Self::ObjArray(_)
            | Self::ClonesArray(_)
            | Self::Map(_)
            | Self::Dynamic(_) => None,
        }
    }

    /// Returns the decoded `TMap` view when the object is a `TMap`.
    #[must_use]
    pub fn as_map(&self) -> Option<&MapObject> {
        match self {
            Self::Map(object) => Some(object),
            Self::Named(_)
            | Self::Directory(_)
            | Self::Tree(_)
            | Self::ObjString(_)
            | Self::ObjArray(_)
            | Self::ClonesArray(_)
            | Self::List(_)
            | Self::Dynamic(_) => None,
        }
    }
}

/// Decoded `TNamed` object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedObject {
    name: String,
    title: String,
}

impl NamedObject {
    /// Returns the object name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the object title.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }
}

pub(crate) fn decode_tnamed(payload: &[u8], offset: u64) -> Result<Object> {
    let mut cursor = BufferCursor::new(payload, offset);
    let byte_count = cursor.read_u32("TNamed payload")?;
    if byte_count & BYTE_COUNT_MASK == 0 {
        return Err(Error::format(
            FormatErrorKind::InvalidLength {
                field: "TNamed byte count",
                value: i64::from(byte_count),
            },
            ErrorContext::default().with_offset(offset),
        ));
    }

    let remaining = usize::try_from(byte_count & !BYTE_COUNT_MASK).map_err(|_| {
        Error::format(
            FormatErrorKind::InvalidLength {
                field: "TNamed byte count",
                value: i64::MAX,
            },
            ErrorContext::default().with_offset(offset),
        )
    })?;

    let total_len = remaining.checked_add(4).ok_or_else(|| {
        Error::format(
            FormatErrorKind::InvalidLength {
                field: "TNamed payload length",
                value: i64::MAX,
            },
            ErrorContext::default().with_offset(offset),
        )
    })?;

    if total_len > payload.len() {
        return Err(Error::format(
            FormatErrorKind::Truncated {
                section: "TNamed payload",
            },
            ErrorContext::default().with_offset(offset),
        ));
    }

    let _named_version = cursor.read_u16("TNamed payload")?;
    let _tobject_version = cursor.read_u16("TNamed payload")?;
    let _unique_id = cursor.read_u32("TNamed payload")?;
    let bits = cursor.read_u32("TNamed payload")?;
    if bits & OBJECT_REFERENCED_BIT != 0 {
        cursor.skip(2, "TNamed payload")?;
    }

    let name = cursor.read_tstring("TNamed payload")?;
    let title = cursor.read_tstring("TNamed payload")?;

    Ok(Object::Named(NamedObject { name, title }))
}

pub(crate) fn decode_tclones_array(
    payload: &[u8],
    offset: u64,
    registry: &crate::rootio::streamer::StreamerRegistry,
) -> Result<Object> {
    let DynamicClonesArrayData {
        name,
        element_class_name,
        element_class_version,
        items,
    } = decode_dynamic_clones_array(payload, offset, registry)?;

    Ok(Object::ClonesArray(ClonesArrayObject::new(
        name,
        element_class_name,
        element_class_version,
        items,
    )))
}

pub(crate) fn decode_collection_object(
    payload: &[u8],
    class_name: &str,
    offset: u64,
    displacement: u32,
) -> Result<Object> {
    let mut cursor = CollectionCursor::new(payload, offset, displacement);
    match cursor.read_object_by_class(class_name, "collection payload")? {
        CollectionObject::ObjString(object) => Ok(Object::ObjString(object)),
        CollectionObject::ObjArray(object) => Ok(Object::ObjArray(object)),
        CollectionObject::List(object) => Ok(Object::List(object)),
        CollectionObject::Map(object) => Ok(Object::Map(object)),
    }
}

struct BufferCursor<'a> {
    bytes: &'a [u8],
    position: usize,
    base_offset: u64,
}

impl<'a> BufferCursor<'a> {
    fn new(bytes: &'a [u8], base_offset: u64) -> Self {
        Self {
            bytes,
            position: 0,
            base_offset,
        }
    }

    fn read_u8(&mut self, section: &'static str) -> Result<u8> {
        let bytes = self.read_array::<1>(section)?;
        Ok(bytes[0])
    }

    fn read_u16(&mut self, section: &'static str) -> Result<u16> {
        let bytes = self.read_array::<2>(section)?;
        Ok(u16::from_be_bytes(bytes))
    }

    fn read_u32(&mut self, section: &'static str) -> Result<u32> {
        let bytes = self.read_array::<4>(section)?;
        Ok(u32::from_be_bytes(bytes))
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
                    ErrorContext::default().with_offset(self.offset()),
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
            .map_err(|_| {
                Error::format(
                    FormatErrorKind::InvalidUtf8,
                    ErrorContext::default().with_offset(self.offset()),
                )
            })
    }

    fn skip(&mut self, len: usize, section: &'static str) -> Result<()> {
        let _ = self.read_bytes(len, section)?;
        Ok(())
    }

    fn read_bytes(&mut self, len: usize, section: &'static str) -> Result<&'a [u8]> {
        let end = self.position.checked_add(len).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "buffer cursor position",
                    value: i64::MAX,
                },
                ErrorContext::default().with_offset(self.offset()),
            )
        })?;

        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                ErrorContext::default().with_offset(self.offset()),
            ));
        }

        let bytes = &self.bytes[self.position..end];
        self.position = end;
        Ok(bytes)
    }

    fn read_array<const N: usize>(&mut self, section: &'static str) -> Result<[u8; N]> {
        let bytes = self.read_bytes(N, section)?;
        let mut array = [0_u8; N];
        array.copy_from_slice(bytes);
        Ok(array)
    }

    fn offset(&self) -> u64 {
        self.base_offset + u64::try_from(self.position).unwrap_or(u64::MAX)
    }
}

#[derive(Clone, Copy, Debug)]
struct CollectionFrame {
    end: usize,
    version: i16,
    start_offset: u64,
}

struct CollectionCursor<'a> {
    bytes: &'a [u8],
    position: usize,
    base_offset: u64,
    displacement: u32,
    class_map: std::collections::HashMap<u32, String>,
    object_map: std::collections::HashMap<u32, CollectionObject>,
}

impl<'a> CollectionCursor<'a> {
    fn new(bytes: &'a [u8], base_offset: u64, displacement: u32) -> Self {
        Self {
            bytes,
            position: 0,
            base_offset,
            displacement,
            class_map: std::collections::HashMap::new(),
            object_map: std::collections::HashMap::new(),
        }
    }

    fn read_object_by_class(
        &mut self,
        class_name: &str,
        section: &'static str,
    ) -> Result<CollectionObject> {
        match class_name {
            "TObjString" => self.read_tobj_string(section),
            "TObjArray" => self.read_tobj_array(section),
            "TList" => self.read_tlist(section),
            "TMap" => self.read_tmap(section),
            other => Err(Error::Unsupported {
                kind: crate::UnsupportedKind::RootClass {
                    class_name: other.to_owned(),
                },
                context: Box::new(
                    ErrorContext::default()
                        .with_class_name(other)
                        .with_offset(self.offset()),
                ),
            }),
        }
    }

    fn read_tobj_string(&mut self, section: &'static str) -> Result<CollectionObject> {
        let frame = self.read_frame(section, "TObjString")?;
        if frame.version < 1 {
            return Err(Error::Unsupported {
                kind: crate::UnsupportedKind::RootClassVersion {
                    class_name: "TObjString".to_owned(),
                    version: frame.version,
                },
                context: Box::new(
                    ErrorContext::default()
                        .with_class_name("TObjString")
                        .with_class_version(frame.version)
                        .with_offset(frame.start_offset),
                ),
            });
        }
        self.read_tobject(section)?;
        let string = self.read_tstring(section)?;
        self.finish_frame(frame, "TObjString payload")?;
        Ok(CollectionObject::obj_string(string))
    }

    fn read_tlist(&mut self, section: &'static str) -> Result<CollectionObject> {
        let frame = self.read_frame(section, "TList")?;
        expect_version("TList", frame, 5)?;
        self.read_tobject(section)?;
        let name = self.read_tstring(section)?;
        let nobjects = self.read_len_i32("TList::nobjects", section)?;
        let mut items = Vec::with_capacity(nobjects);
        for _ in 0..nobjects {
            let object = self.read_object_any(section)?;
            if let Some(object) = object {
                items.push(object);
            }
            let nch = self.read_u8(section)?;
            let option_len = if nch == u8::MAX {
                self.read_len_i32("TList option length", section)?
            } else {
                usize::from(nch)
            };
            self.skip(option_len, section)?;
        }
        self.finish_frame(frame, "TList payload")?;
        Ok(CollectionObject::list(name, items))
    }

    fn read_tobj_array(&mut self, section: &'static str) -> Result<CollectionObject> {
        let frame = self.read_frame(section, "TObjArray")?;
        expect_version("TObjArray", frame, 3)?;
        self.read_tobject(section)?;
        let name = self.read_tstring(section)?;
        let nobjects = self.read_len_i32("TObjArray::nobjects", section)?;
        let _lower_bound = self.read_i32(section)?;
        let mut items = Vec::with_capacity(nobjects);
        for _ in 0..nobjects {
            items.push(self.read_object_any(section)?);
        }
        self.finish_frame(frame, "TObjArray payload")?;
        Ok(CollectionObject::obj_array(name, items))
    }

    fn read_tmap(&mut self, section: &'static str) -> Result<CollectionObject> {
        let frame = self.read_frame(section, "TMap")?;
        if !(1..=3).contains(&frame.version) {
            return Err(Error::Unsupported {
                kind: crate::UnsupportedKind::RootClassVersion {
                    class_name: "TMap".to_owned(),
                    version: frame.version,
                },
                context: Box::new(
                    ErrorContext::default()
                        .with_class_name("TMap")
                        .with_class_version(frame.version)
                        .with_offset(frame.start_offset),
                ),
            });
        }
        let mut name = String::from("TMap");
        if frame.version > 2 {
            self.read_tobject(section)?;
        }
        if frame.version > 1 {
            name = self.read_tstring(section)?;
        }
        let nobjects = self.read_len_i32("TMap::fNobjects", section)?;
        let mut entries = Vec::with_capacity(nobjects);
        for _ in 0..nobjects {
            let key = self
                .read_object_any(section)?
                .ok_or_else(|| Error::Unsupported {
                    kind: crate::UnsupportedKind::Feature {
                        name: "null TMap key",
                    },
                    context: Box::new(ErrorContext::default().with_offset(frame.start_offset)),
                })?;
            let value = self
                .read_object_any(section)?
                .ok_or_else(|| Error::Unsupported {
                    kind: crate::UnsupportedKind::Feature {
                        name: "null TMap value",
                    },
                    context: Box::new(ErrorContext::default().with_offset(frame.start_offset)),
                })?;
            entries.push((key, value));
        }
        self.finish_frame(frame, "TMap payload")?;
        Ok(CollectionObject::map(name, entries))
    }

    fn read_object_any(&mut self, section: &'static str) -> Result<Option<CollectionObject>> {
        let wrapper_start = self.relative_offset()?;
        let first = self.read_u32(section)?;
        let (frame_end, tag) = if first & BYTE_COUNT_MASK != 0 && first != NEW_CLASS_TAG {
            let remaining = usize::try_from(first & !BYTE_COUNT_MASK).map_err(|_| {
                Error::format(
                    FormatErrorKind::InvalidLength {
                        field: "object byte count",
                        value: i64::MAX,
                    },
                    ErrorContext::default().with_offset(self.offset()),
                )
            })?;
            let end = self.position.checked_add(remaining).ok_or_else(|| {
                Error::format(
                    FormatErrorKind::InvalidLength {
                        field: "object byte count",
                        value: i64::MAX,
                    },
                    ErrorContext::default().with_offset(self.offset()),
                )
            })?;
            if end > self.bytes.len() {
                return Err(Error::format(
                    FormatErrorKind::Truncated { section },
                    ErrorContext::default().with_offset(self.offset()),
                ));
            }
            (Some(end), self.read_u32(section)?)
        } else {
            (None, first)
        };

        if tag == 0 {
            if let Some(end) = frame_end {
                self.position = end;
            }
            return Ok(None);
        }

        if tag & CLASS_MASK == 0 {
            let object = self.object_map.get(&tag).cloned().ok_or_else(|| {
                Error::format(
                    FormatErrorKind::InvalidOffset {
                        field: "object reference tag",
                        value: u64::from(tag),
                    },
                    ErrorContext::default().with_offset(self.offset()),
                )
            })?;
            if let Some(end) = frame_end
                && self.position != end
            {
                return Err(Error::format(
                    FormatErrorKind::ImpossibleRange {
                        what: "object reference payload length",
                    },
                    ErrorContext::default().with_offset(self.offset()),
                ));
            }
            return Ok(Some(object));
        }

        let class_name = if tag == NEW_CLASS_TAG {
            let class_name = self.read_cstring(section)?;
            let class_tag = wrapper_start
                .checked_add(self.displacement)
                .and_then(|start| start.checked_add(4))
                .and_then(|start| start.checked_add(MAP_OFFSET))
                .ok_or_else(|| {
                    Error::format(
                        FormatErrorKind::InvalidOffset {
                            field: "class reference tag",
                            value: u64::from(wrapper_start),
                        },
                        ErrorContext::default().with_offset(self.offset()),
                    )
                })?;
            self.class_map.insert(class_tag, class_name.clone());
            class_name
        } else {
            let class_tag = tag & !CLASS_MASK;
            self.class_map.get(&class_tag).cloned().ok_or_else(|| {
                Error::format(
                    FormatErrorKind::InvalidOffset {
                        field: "class reference tag",
                        value: u64::from(class_tag),
                    },
                    ErrorContext::default().with_offset(self.offset()),
                )
            })?
        };

        let object = self.read_object_by_class(&class_name, section)?;
        let object_tag = wrapper_start
            .checked_add(self.displacement)
            .and_then(|start| start.checked_add(MAP_OFFSET))
            .ok_or_else(|| {
                Error::format(
                    FormatErrorKind::InvalidOffset {
                        field: "object reference tag",
                        value: u64::from(wrapper_start),
                    },
                    ErrorContext::default().with_offset(self.offset()),
                )
            })?;
        self.object_map.insert(object_tag, object.clone());

        if let Some(end) = frame_end
            && self.position != end
        {
            return Err(Error::format(
                FormatErrorKind::ImpossibleRange {
                    what: "object payload length",
                },
                ErrorContext::default().with_offset(self.offset()),
            ));
        }

        Ok(Some(object))
    }

    fn read_frame(
        &mut self,
        section: &'static str,
        field: &'static str,
    ) -> Result<CollectionFrame> {
        let start_offset = self.offset();
        let byte_count = self.read_u32(section)?;
        if byte_count & BYTE_COUNT_MASK == 0 {
            return Err(Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::from(byte_count),
                },
                ErrorContext::default().with_offset(start_offset),
            ));
        }
        let remaining = usize::try_from(byte_count & !BYTE_COUNT_MASK).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::MAX,
                },
                ErrorContext::default().with_offset(start_offset),
            )
        })?;
        let end = self.position.checked_add(remaining).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::MAX,
                },
                ErrorContext::default().with_offset(start_offset),
            )
        })?;
        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                ErrorContext::default().with_offset(start_offset),
            ));
        }
        let version = self.read_i16(section)?;
        Ok(CollectionFrame {
            end,
            version,
            start_offset,
        })
    }

    fn finish_frame(&mut self, frame: CollectionFrame, what: &'static str) -> Result<()> {
        if self.position != frame.end {
            return Err(Error::format(
                FormatErrorKind::ImpossibleRange { what },
                ErrorContext::default().with_offset(frame.start_offset),
            ));
        }
        Ok(())
    }

    fn read_tobject(&mut self, section: &'static str) -> Result<()> {
        let _version = self.read_u16(section)?;
        let _unique_id = self.read_u32(section)?;
        let bits = self.read_u32(section)?;
        if bits & OBJECT_REFERENCED_BIT != 0 {
            let _pid = self.read_u16(section)?;
        }
        Ok(())
    }

    fn read_u8(&mut self, section: &'static str) -> Result<u8> {
        let bytes = self.read_array::<1>(section)?;
        Ok(bytes[0])
    }

    fn read_i16(&mut self, section: &'static str) -> Result<i16> {
        let bytes = self.read_array::<2>(section)?;
        Ok(i16::from_be_bytes(bytes))
    }

    fn read_u16(&mut self, section: &'static str) -> Result<u16> {
        let bytes = self.read_array::<2>(section)?;
        Ok(u16::from_be_bytes(bytes))
    }

    fn read_i32(&mut self, section: &'static str) -> Result<i32> {
        let bytes = self.read_array::<4>(section)?;
        Ok(i32::from_be_bytes(bytes))
    }

    fn read_u32(&mut self, section: &'static str) -> Result<u32> {
        let bytes = self.read_array::<4>(section)?;
        Ok(u32::from_be_bytes(bytes))
    }

    fn read_len_i32(&mut self, field: &'static str, section: &'static str) -> Result<usize> {
        let value = self.read_i32(section)?;
        usize::try_from(value).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::from(value),
                },
                ErrorContext::default().with_offset(self.offset()),
            )
        })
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
                    ErrorContext::default().with_offset(self.offset()),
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
            .map_err(|_| {
                Error::format(
                    FormatErrorKind::InvalidUtf8,
                    ErrorContext::default().with_offset(self.offset()),
                )
            })
    }

    fn read_cstring(&mut self, section: &'static str) -> Result<String> {
        let start = self.position;
        let end = self.bytes[start..]
            .iter()
            .position(|byte| *byte == 0)
            .ok_or_else(|| {
                Error::format(
                    FormatErrorKind::Truncated { section },
                    ErrorContext::default().with_offset(self.offset()),
                )
            })?;
        let end = start + end;
        let bytes = &self.bytes[start..end];
        self.position = end + 1;
        std::str::from_utf8(bytes).map(str::to_owned).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidUtf8,
                ErrorContext::default().with_offset(self.offset()),
            )
        })
    }

    fn skip(&mut self, len: usize, section: &'static str) -> Result<()> {
        let _bytes = self.read_bytes(len, section)?;
        Ok(())
    }

    fn read_bytes(&mut self, len: usize, section: &'static str) -> Result<&'a [u8]> {
        let end = self.position.checked_add(len).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "buffer cursor position",
                    value: i64::MAX,
                },
                ErrorContext::default().with_offset(self.offset()),
            )
        })?;
        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                ErrorContext::default().with_offset(self.offset()),
            ));
        }
        let bytes = &self.bytes[self.position..end];
        self.position = end;
        Ok(bytes)
    }

    fn read_array<const N: usize>(&mut self, section: &'static str) -> Result<[u8; N]> {
        let bytes = self.read_bytes(N, section)?;
        let mut array = [0_u8; N];
        array.copy_from_slice(bytes);
        Ok(array)
    }

    fn relative_offset(&self) -> Result<u32> {
        u32::try_from(self.position).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidOffset {
                    field: "buffer cursor position",
                    value: u64::MAX,
                },
                ErrorContext::default().with_offset(self.offset()),
            )
        })
    }

    fn offset(&self) -> u64 {
        self.base_offset + u64::try_from(self.position).unwrap_or(u64::MAX)
    }
}

fn expect_version(class_name: &str, frame: CollectionFrame, expected: i16) -> Result<()> {
    if frame.version != expected {
        return Err(Error::Unsupported {
            kind: crate::UnsupportedKind::RootClassVersion {
                class_name: class_name.to_owned(),
                version: frame.version,
            },
            context: Box::new(
                ErrorContext::default()
                    .with_class_name(class_name)
                    .with_class_version(frame.version)
                    .with_offset(frame.start_offset),
            ),
        });
    }
    Ok(())
}
