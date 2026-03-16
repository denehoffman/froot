use std::rc::Rc;

use crate::file::FileState;
use crate::layout::layout_objects_into_dynamic;
use crate::object::{NamedObject, Object};
use crate::raw::tree::decode_tree;
use crate::root_object::decode::{
    CollectionDecodeBackend, CollectionFrame, read_collection_object_by_class,
};
use crate::root_object::dynamic::{DynamicClonesArrayData, decode_dynamic_clones_array};
use crate::root_object::{ClonesArrayObject, CollectionObject};
use crate::rootio::payload::ObjectCursor;
use crate::rootio::refs::{ObjectRefState, ReadObjectRefBackend};
use crate::rootio::streamer::StreamerRegistry;
use crate::{Error, ErrorContext, FormatErrorKind, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuiltinRootObjectClass {
    Named,
    Collection(CollectionRootObjectClass),
    ClonesArray,
    DirectoryFile,
    Tree,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CollectionRootObjectClass {
    ObjString,
    ObjArray,
    List,
    Map,
}

impl BuiltinRootObjectClass {
    pub(crate) fn from_class_name(class_name: &str) -> Option<Self> {
        match class_name {
            "TNamed" => Some(Self::Named),
            "TObjString" => Some(Self::Collection(CollectionRootObjectClass::ObjString)),
            "TObjArray" => Some(Self::Collection(CollectionRootObjectClass::ObjArray)),
            "TList" => Some(Self::Collection(CollectionRootObjectClass::List)),
            "TMap" => Some(Self::Collection(CollectionRootObjectClass::Map)),
            "TClonesArray" => Some(Self::ClonesArray),
            "TDirectoryFile" => Some(Self::DirectoryFile),
            "TTree" => Some(Self::Tree),
            _ => None,
        }
    }
}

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
    state: &FileState,
) -> Result<Object> {
    let DynamicClonesArrayData {
        name,
        element_class_name,
        element_class_version,
        items,
    } = decode_dynamic_clones_array(payload, offset, registry, Some(state))?;

    Ok(Object::ClonesArray(ClonesArrayObject::new(
        name,
        element_class_name,
        element_class_version,
        layout_objects_into_dynamic(items),
    )))
}

pub(crate) fn decode_tree_payload(
    payload: &[u8],
    offset: u64,
    displacement: u32,
    path: String,
    state: Rc<FileState>,
) -> Result<crate::tree::Tree> {
    decode_tree(payload, offset, displacement, path, state)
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
    refs: Rc<ObjectRefState<CollectionObject>>,
}

impl<'a> CollectionCursor<'a> {
    fn new(bytes: &'a [u8], base_offset: u64, displacement: u32) -> Self {
        Self {
            cursor: ObjectCursor::new(bytes, base_offset),
            displacement,
            refs: Rc::new(ObjectRefState::default()),
        }
    }

    fn read_object_any(&mut self, section: &'static str) -> Result<Option<CollectionObject>> {
        let refs = Rc::clone(&self.refs);
        refs.read_object_any(
            self.displacement,
            self,
            section,
            |backend, class_name, section| {
                read_collection_object_by_class(backend, class_name, section)
            },
        )
    }

    fn offset(&self) -> u64 {
        self.cursor.offset()
    }
}

impl ReadObjectRefBackend for CollectionCursor<'_> {
    fn read_object_ref_u32(&mut self, section: &'static str) -> Result<u32> {
        self.cursor
            .read_u32(section, ErrorContext::default().with_offset(self.offset()))
    }

    fn read_object_ref_cstring(&mut self, section: &'static str) -> Result<String> {
        self.cursor
            .read_cstring(section, ErrorContext::default().with_offset(self.offset()))
    }

    fn read_object_ref_relative_offset(&self) -> Result<u32> {
        self.cursor
            .relative_offset_u32(ErrorContext::default().with_offset(self.offset()))
    }

    fn read_object_ref_position(&self) -> usize {
        self.cursor.position()
    }

    fn set_object_ref_position(&mut self, position: usize) {
        self.cursor.set_position(position);
    }

    fn read_object_ref_len(&self) -> usize {
        self.cursor.len()
    }

    fn object_ref_context(&self) -> ErrorContext {
        ErrorContext::default().with_offset(self.offset())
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
