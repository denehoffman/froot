use crate::object::{NamedObject, Object};
use crate::root_object::cursor::ObjectCursor;
use crate::root_object::decode::{
    CollectionDecodeBackend, CollectionFrame, read_collection_object_by_class,
};
use crate::root_object::dynamic::{DynamicClonesArrayData, decode_dynamic_clones_array};
use crate::root_object::{ClonesArrayObject, CollectionObject};
use crate::rootio::streamer::StreamerRegistry;
use crate::{Error, ErrorContext, FormatErrorKind, Result};

const BYTE_COUNT_MASK: u32 = 0x4000_0000;
const CLASS_MASK: u32 = 0x8000_0000;
const NEW_CLASS_TAG: u32 = 0xffff_ffff;
const MAP_OFFSET: u32 = 2;

pub(crate) fn decode_tnamed(payload: &[u8], offset: u64) -> Result<Object> {
    let mut cursor = ObjectCursor::new(payload, offset);
    let context = ErrorContext::default().with_offset(offset);
    let frame = cursor.read_frame("TNamed payload", "TNamed byte count", context.clone())?;
    cursor.read_tobject_header("TNamed payload", context.clone())?;
    let name = cursor.read_tstring("TNamed payload", true, context.clone())?;
    let title = cursor.read_tstring("TNamed payload", true, context.clone())?;
    cursor.finish_frame(frame, "TNamed payload", context)?;

    Ok(Object::Named(NamedObject { name, title }))
}

pub(crate) fn decode_tclones_array(
    payload: &[u8],
    offset: u64,
    registry: &StreamerRegistry,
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
    match read_collection_object_by_class(&mut cursor, class_name, "collection payload")? {
        CollectionObject::ObjString(object) => Ok(Object::ObjString(object)),
        CollectionObject::ObjArray(object) => Ok(Object::ObjArray(object)),
        CollectionObject::List(object) => Ok(Object::List(object)),
        CollectionObject::Map(object) => Ok(Object::Map(object)),
    }
}

struct CollectionCursor<'a> {
    cursor: ObjectCursor<'a>,
    displacement: u32,
    class_map: std::collections::HashMap<u32, String>,
    object_map: std::collections::HashMap<u32, CollectionObject>,
}

impl<'a> CollectionCursor<'a> {
    fn new(bytes: &'a [u8], base_offset: u64, displacement: u32) -> Self {
        Self {
            cursor: ObjectCursor::new(bytes, base_offset),
            displacement,
            class_map: std::collections::HashMap::new(),
            object_map: std::collections::HashMap::new(),
        }
    }

    fn read_object_any(&mut self, section: &'static str) -> Result<Option<CollectionObject>> {
        let wrapper_start = self.relative_offset()?;
        let first = self
            .cursor
            .read_u32(section, ErrorContext::default().with_offset(self.offset()))?;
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
            let end = self
                .cursor
                .position()
                .checked_add(remaining)
                .ok_or_else(|| {
                    Error::format(
                        FormatErrorKind::InvalidLength {
                            field: "object byte count",
                            value: i64::MAX,
                        },
                        ErrorContext::default().with_offset(self.offset()),
                    )
                })?;
            if end > self.cursor.len() {
                return Err(Error::format(
                    FormatErrorKind::Truncated { section },
                    ErrorContext::default().with_offset(self.offset()),
                ));
            }
            (
                Some(end),
                self.cursor
                    .read_u32(section, ErrorContext::default().with_offset(self.offset()))?,
            )
        } else {
            (None, first)
        };

        if tag == 0 {
            if let Some(end) = frame_end {
                self.cursor.set_position(end);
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
                && self.cursor.position() != end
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

        let object = read_collection_object_by_class(self, &class_name, section)?;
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
            && self.cursor.position() != end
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

    fn read_cstring(&mut self, section: &'static str) -> Result<String> {
        self.cursor
            .read_cstring(section, ErrorContext::default().with_offset(self.offset()))
    }

    fn relative_offset(&self) -> Result<u32> {
        self.cursor
            .relative_offset_u32(ErrorContext::default().with_offset(self.offset()))
    }

    fn offset(&self) -> u64 {
        self.cursor.offset()
    }
}

impl CollectionDecodeBackend for CollectionCursor<'_> {
    fn read_collection_frame(
        &mut self,
        section: &'static str,
        class_name: &'static str,
    ) -> Result<CollectionFrame> {
        self.cursor.read_frame(
            section,
            class_name,
            ErrorContext::default().with_offset(self.offset()),
        )
    }

    fn finish_collection_frame(
        &mut self,
        frame: CollectionFrame,
        what: &'static str,
    ) -> Result<()> {
        self.cursor.finish_frame(
            frame,
            what,
            ErrorContext::default().with_offset(frame.start_offset),
        )
    }

    fn read_tobject_header(&mut self, section: &'static str) -> Result<()> {
        self.cursor
            .read_tobject_header(section, ErrorContext::default().with_offset(self.offset()))
    }

    fn read_tstring(&mut self, section: &'static str) -> Result<String> {
        self.cursor.read_tstring(
            section,
            true,
            ErrorContext::default().with_offset(self.offset()),
        )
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

    fn read_i32(&mut self, section: &'static str) -> Result<i32> {
        self.cursor
            .read_i32(section, ErrorContext::default().with_offset(self.offset()))
    }

    fn read_u8(&mut self, section: &'static str) -> Result<u8> {
        self.cursor
            .read_u8(section, ErrorContext::default().with_offset(self.offset()))
    }

    fn skip(&mut self, len: usize, section: &'static str) -> Result<()> {
        self.cursor.skip(
            len,
            section,
            ErrorContext::default().with_offset(self.offset()),
        )
    }

    fn read_collection_object_any(
        &mut self,
        section: &'static str,
        _what: &'static str,
        _offset: u64,
    ) -> Result<Option<CollectionObject>> {
        self.read_object_any(section)
    }

    fn unsupported_root_class(&self, class_name: &str) -> Error {
        Error::Unsupported {
            kind: crate::UnsupportedKind::RootClass {
                class_name: class_name.to_owned(),
            },
            context: Box::new(
                ErrorContext::default()
                    .with_class_name(class_name)
                    .with_offset(self.offset()),
            ),
        }
    }

    fn unsupported_root_class_version(
        &self,
        class_name: &'static str,
        version: i16,
        offset: u64,
    ) -> Error {
        Error::Unsupported {
            kind: crate::UnsupportedKind::RootClassVersion {
                class_name: class_name.to_owned(),
                version,
            },
            context: Box::new(
                ErrorContext::default()
                    .with_class_name(class_name)
                    .with_class_version(version)
                    .with_offset(offset),
            ),
        }
    }

    fn unsupported_feature(&self, name: &'static str, offset: u64) -> Error {
        Error::Unsupported {
            kind: crate::UnsupportedKind::Feature { name },
            context: Box::new(ErrorContext::default().with_offset(offset)),
        }
    }
}
