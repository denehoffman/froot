use std::rc::Rc;

use crate::codec::KeyedObjectInfo;
use crate::directory::Directory;
use crate::error::unsupported_root_class_with_streamers;
use crate::file::FileState;
use crate::object::Object;
use crate::raw::file::{DirectoryHeader, read_directory_header};
use crate::raw::key::{RawKey, read_object_payload};
use crate::rootio::streamer::has_known_custom_streamer;
use crate::value::builtin::{
    decode_collection_object, decode_tclones_array, decode_tnamed, decode_tree_payload,
};
use crate::value::dynamic::decode_dynamic_object;
use crate::{ErrorContext, Result};

pub(crate) fn decode_keyed_object(
    state: Rc<FileState>,
    file_version: u32,
    raw: &RawKey,
    path: &str,
    context: ErrorContext,
) -> Result<Object> {
    let request = KeyedDecodeRequest {
        state: Rc::clone(&state),
        file_version,
        raw,
        path,
        context: context.clone(),
    };
    if let Some(decoder) = state.user_keyed_decoder(raw.class_name()) {
        let payload = request.read_payload()?;
        let info = request.info();
        return decoder.decode_keyed_object(&payload, &info);
    }
    if let Some(codec) = BUILTIN_KEYED_CODECS.find(raw.class_name()) {
        return codec.decode(request);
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

trait KeyedObjectCodec: Sync {
    fn class_name(&self) -> &'static str;

    fn decode(&self, request: KeyedDecodeRequest<'_>) -> Result<Object>;
}

struct KeyedDecodeRequest<'a> {
    state: Rc<FileState>,
    file_version: u32,
    raw: &'a RawKey,
    path: &'a str,
    context: ErrorContext,
}

impl KeyedDecodeRequest<'_> {
    fn read_payload(&self) -> Result<Vec<u8>> {
        read_key_payload(self.state.as_ref(), self.raw, &self.context)
    }

    fn info(&self) -> KeyedObjectInfo {
        KeyedObjectInfo::new(
            self.raw.class_name(),
            self.raw.name(),
            self.raw.title(),
            self.path,
            self.file_version,
            u32::from(self.raw.key_len()),
            self.raw.payload_offset(),
        )
    }
}

struct KeyedCodecRegistry {
    codecs: &'static [&'static dyn KeyedObjectCodec],
}

impl KeyedCodecRegistry {
    const fn new(codecs: &'static [&'static dyn KeyedObjectCodec]) -> Self {
        Self { codecs }
    }

    fn find(&self, class_name: &str) -> Option<&'static dyn KeyedObjectCodec> {
        self.codecs
            .iter()
            .copied()
            .find(|codec| codec.class_name() == class_name)
    }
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
static BUILTIN_KEYED_CODECS: KeyedCodecRegistry = KeyedCodecRegistry::new(&[
    &NAMED_CODEC,
    &OBJ_STRING_CODEC,
    &OBJ_ARRAY_CODEC,
    &LIST_CODEC,
    &MAP_CODEC,
    &CLONES_CODEC,
    &DIRECTORY_CODEC,
    &TREE_CODEC,
]);

impl KeyedObjectCodec for NamedKeyedCodec {
    fn class_name(&self) -> &'static str {
        "TNamed"
    }

    fn decode(&self, request: KeyedDecodeRequest<'_>) -> Result<Object> {
        let payload = request.read_payload()?;
        decode_tnamed(&payload, request.raw.payload_offset())
    }
}

impl KeyedObjectCodec for CollectionKeyedCodec {
    fn class_name(&self) -> &'static str {
        self.class_name
    }

    fn decode(&self, request: KeyedDecodeRequest<'_>) -> Result<Object> {
        let payload = request.read_payload()?;
        decode_collection_object(
            &payload,
            self.class_name,
            request.raw.payload_offset(),
            u32::from(request.raw.key_len()),
        )
    }
}

impl KeyedObjectCodec for ClonesArrayKeyedCodec {
    fn class_name(&self) -> &'static str {
        "TClonesArray"
    }

    fn decode(&self, request: KeyedDecodeRequest<'_>) -> Result<Object> {
        let registry = request
            .state
            .streamer_registry()
            .map_err(|error| error.with_context(request.context.clone()))?;
        let payload = request.read_payload()?;
        decode_tclones_array(
            &payload,
            request.raw.payload_offset(),
            registry.as_ref(),
            request.state.as_ref(),
        )
    }
}

impl KeyedObjectCodec for DirectoryFileKeyedCodec {
    fn class_name(&self) -> &'static str {
        "TDirectoryFile"
    }

    fn decode(&self, request: KeyedDecodeRequest<'_>) -> Result<Object> {
        let header = read_directory_header(
            request.state.source.borrow_mut().reader_mut(),
            request.raw.seek_key(),
            u32::from(request.raw.key_len()),
            request.file_version,
            "directory record",
        )
        .map_err(|error| error.with_context(request.context))?;

        Ok(decode_directory_object(
            request.state,
            request.file_version,
            header,
            request.path.to_owned(),
            request.raw.name().to_owned(),
            request.raw.title().to_owned(),
        ))
    }
}

impl KeyedObjectCodec for TreeKeyedCodec {
    fn class_name(&self) -> &'static str {
        "TTree"
    }

    fn decode(&self, request: KeyedDecodeRequest<'_>) -> Result<Object> {
        let payload = request.read_payload()?;
        decode_tree_payload(
            &payload,
            request.raw.payload_offset(),
            u32::from(request.raw.key_len()),
            request.path.to_owned(),
            request.state,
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
    Object::Directory(Directory::nested(
        state,
        file_version,
        header,
        path,
        name,
        title,
    ))
}
