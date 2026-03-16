use std::rc::Rc;

use crate::error::unsupported_root_class_with_streamers;
use crate::file::FileState;
use crate::object::Object;
use crate::raw::file::{DirectoryHeader, read_directory_header};
use crate::raw::key::{RawKey, read_object_payload};
use crate::root_object::builtin::{
    BuiltinRootObjectClass, decode_collection_object, decode_tclones_array, decode_tnamed,
    decode_tree_payload,
};
use crate::root_object::dynamic::decode_dynamic_object;
use crate::rootio::streamer::has_known_custom_streamer;
use crate::{ErrorContext, Result};

pub(crate) fn decode_keyed_object(
    state: Rc<FileState>,
    file_version: u32,
    raw: &RawKey,
    path: &str,
    context: ErrorContext,
) -> Result<Object> {
    if let Some(codec) = builtin_keyed_codec(raw.class_name()) {
        return codec.decode(state, file_version, raw, path, context);
    }

    let versions = state.streamer_versions(raw.class_name());
    if has_known_custom_streamer(raw.class_name()) {
        return decode_custom_keyed_object(state, raw, versions, context);
    }

    if versions.is_none() {
        return Err(unsupported_root_class_with_streamers(
            raw.class_name(),
            None,
            None,
            context,
        ));
    }

    decode_dynamic_keyed_object(state, raw, versions.unwrap_or_default(), context)
}

trait KeyedObjectCodec {
    fn decode(
        &self,
        state: Rc<FileState>,
        file_version: u32,
        raw: &RawKey,
        path: &str,
        context: ErrorContext,
    ) -> Result<Object>;
}

struct NamedKeyedCodec;
struct CollectionKeyedCodec {
    class_name: &'static str,
}
struct ClonesArrayKeyedCodec;
struct DirectoryFileKeyedCodec;
struct TreeKeyedCodec;

static NAMED_CODEC: NamedKeyedCodec = NamedKeyedCodec;
static OBJ_STRING_CODEC: CollectionKeyedCodec = CollectionKeyedCodec {
    class_name: "TObjString",
};
static OBJ_ARRAY_CODEC: CollectionKeyedCodec = CollectionKeyedCodec {
    class_name: "TObjArray",
};
static LIST_CODEC: CollectionKeyedCodec = CollectionKeyedCodec {
    class_name: "TList",
};
static MAP_CODEC: CollectionKeyedCodec = CollectionKeyedCodec { class_name: "TMap" };
static CLONES_CODEC: ClonesArrayKeyedCodec = ClonesArrayKeyedCodec;
static DIRECTORY_CODEC: DirectoryFileKeyedCodec = DirectoryFileKeyedCodec;
static TREE_CODEC: TreeKeyedCodec = TreeKeyedCodec;

fn builtin_keyed_codec(class_name: &str) -> Option<&'static dyn KeyedObjectCodec> {
    match BuiltinRootObjectClass::from_class_name(class_name)? {
        BuiltinRootObjectClass::Named => Some(&NAMED_CODEC),
        BuiltinRootObjectClass::Collection(class) => Some(match class {
            crate::root_object::builtin::CollectionRootObjectClass::ObjString => &OBJ_STRING_CODEC,
            crate::root_object::builtin::CollectionRootObjectClass::ObjArray => &OBJ_ARRAY_CODEC,
            crate::root_object::builtin::CollectionRootObjectClass::List => &LIST_CODEC,
            crate::root_object::builtin::CollectionRootObjectClass::Map => &MAP_CODEC,
        }),
        BuiltinRootObjectClass::ClonesArray => Some(&CLONES_CODEC),
        BuiltinRootObjectClass::DirectoryFile => Some(&DIRECTORY_CODEC),
        BuiltinRootObjectClass::Tree => Some(&TREE_CODEC),
    }
}

impl KeyedObjectCodec for NamedKeyedCodec {
    fn decode(
        &self,
        state: Rc<FileState>,
        _file_version: u32,
        raw: &RawKey,
        _path: &str,
        context: ErrorContext,
    ) -> Result<Object> {
        let payload = read_key_payload(state.as_ref(), raw, &context)?;
        decode_tnamed(&payload, raw.payload_offset())
    }
}

impl KeyedObjectCodec for CollectionKeyedCodec {
    fn decode(
        &self,
        state: Rc<FileState>,
        _file_version: u32,
        raw: &RawKey,
        _path: &str,
        context: ErrorContext,
    ) -> Result<Object> {
        let payload = read_key_payload(state.as_ref(), raw, &context)?;
        decode_collection_object(
            &payload,
            self.class_name,
            raw.payload_offset(),
            u32::from(raw.key_len()),
        )
    }
}

impl KeyedObjectCodec for ClonesArrayKeyedCodec {
    fn decode(
        &self,
        state: Rc<FileState>,
        _file_version: u32,
        raw: &RawKey,
        _path: &str,
        context: ErrorContext,
    ) -> Result<Object> {
        let registry = state
            .streamer_registry()
            .map_err(|error| error.with_context(context.clone()))?;
        let payload = read_key_payload(state.as_ref(), raw, &context)?;
        decode_tclones_array(
            &payload,
            raw.payload_offset(),
            registry.as_ref(),
            state.as_ref(),
        )
    }
}

impl KeyedObjectCodec for DirectoryFileKeyedCodec {
    fn decode(
        &self,
        state: Rc<FileState>,
        file_version: u32,
        raw: &RawKey,
        path: &str,
        context: ErrorContext,
    ) -> Result<Object> {
        let header = read_directory_header(
            state.source.borrow_mut().reader_mut(),
            raw.seek_key(),
            u32::from(raw.key_len()),
            file_version,
            "directory record",
        )
        .map_err(|error| error.with_context(context))?;

        Ok(decode_directory_object(
            state,
            file_version,
            header,
            path.to_owned(),
            raw.name().to_owned(),
            raw.title().to_owned(),
        ))
    }
}

impl KeyedObjectCodec for TreeKeyedCodec {
    fn decode(
        &self,
        state: Rc<FileState>,
        _file_version: u32,
        raw: &RawKey,
        path: &str,
        context: ErrorContext,
    ) -> Result<Object> {
        let payload = read_key_payload(state.as_ref(), raw, &context)?;
        decode_tree_payload(
            &payload,
            raw.payload_offset(),
            u32::from(raw.key_len()),
            path.to_owned(),
            state,
        )
        .map(Object::Tree)
    }
}

fn decode_dynamic_keyed_object(
    state: Rc<FileState>,
    raw: &RawKey,
    versions: Vec<i16>,
    context: ErrorContext,
) -> Result<Object> {
    let registry = state
        .streamer_registry()
        .map_err(|error| error.with_context(context.clone()))?;
    let payload = read_key_payload(state.as_ref(), raw, &context)?;

    match decode_dynamic_object(
        &payload,
        raw.class_name(),
        raw.name(),
        raw.title(),
        raw.payload_offset(),
        registry.as_ref(),
    ) {
        Ok(object) => Ok(Object::Dynamic(object)),
        Err(error) => {
            let Some((_, decoder)) = state.user_decoder_for_versions(raw.class_name(), &versions)
            else {
                return Err(error);
            };
            decoder
                .decode_object(&payload, raw.name(), raw.title(), raw.payload_offset())
                .map(Object::Dynamic)
        }
    }
}

fn decode_custom_keyed_object(
    state: Rc<FileState>,
    raw: &RawKey,
    versions: Option<Vec<i16>>,
    context: ErrorContext,
) -> Result<Object> {
    let available_versions = versions.unwrap_or_default();
    let payload = read_key_payload(state.as_ref(), raw, &context)?;
    let (version, decoder) = state
        .user_decoder_for_versions(raw.class_name(), &available_versions)
        .ok_or_else(|| {
            unsupported_root_class_with_streamers(
                raw.class_name(),
                (!available_versions.is_empty()).then_some(available_versions.clone()),
                Some(state.user_decoder_versions(raw.class_name()))
                    .filter(|decoder_versions| !decoder_versions.is_empty()),
                context.clone(),
            )
        })?;
    decoder
        .decode_object(&payload, raw.name(), raw.title(), raw.payload_offset())
        .map_err(|error| {
            let mut version_context = context.clone();
            version_context.class_version = Some(version);
            error.with_context(version_context)
        })
        .map(Object::Dynamic)
}

fn read_key_payload(state: &FileState, raw: &RawKey, context: &ErrorContext) -> Result<Vec<u8>> {
    let mut source = state.source.borrow_mut();
    read_object_payload(source.reader_mut(), raw)
        .map_err(|error| error.with_context(context.clone()))
}

fn decode_directory_object(
    state: Rc<FileState>,
    file_version: u32,
    header: DirectoryHeader,
    path: String,
    name: String,
    title: String,
) -> Object {
    Object::Directory(crate::directory::Directory::nested(
        state,
        file_version,
        header,
        path,
        name,
        title,
    ))
}
