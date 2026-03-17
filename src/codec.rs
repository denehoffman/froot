use std::cell::RefCell;
use std::fmt;
use std::path::Path;
use std::rc::Rc;

use crate::Result;
use crate::directory::DirectoryWriter;
use crate::dynamic::DynamicObject;
use crate::object::Object;
use crate::rootio::streamer::StreamerRegistry;
use crate::streamer::StreamerInfo;

/// Read-side hook for user-supplied custom ROOT object decoders.
///
/// This trait is intended for classes where schema-driven decoding is not
/// sufficient, such as handwritten/custom ROOT `Streamer()` implementations.
/// The current first slice is read-only and object-focused.
pub trait RootObjectDecoder {
    /// The ROOT class name this decoder handles.
    fn class_name(&self) -> &str;

    /// The declared ROOT class version this decoder handles.
    fn class_version(&self) -> i16;

    /// Decodes one object payload into a dynamic object.
    fn decode_object(
        &self,
        payload: &[u8],
        name: &str,
        title: &str,
        offset: u64,
    ) -> Result<DynamicObject>;
}

/// Write-side hook for user-supplied custom ROOT object encoders.
///
/// This trait is intended for classes where generic schema-driven
/// serialization from [`crate::ToDynamicObject`] is not sufficient. The
/// current first slice applies only to top-level object writing.
pub trait RootObjectEncoder {
    /// The ROOT class name this encoder handles.
    fn class_name(&self) -> &str;

    /// The declared ROOT class version this encoder handles.
    fn class_version(&self) -> i16;

    /// Encodes one dynamic object into the full ROOT object payload bytes
    /// stored under a `TKey`.
    fn encode_object(&self, object: &DynamicObject) -> Result<Vec<u8>>;
}

/// Metadata describing one keyed ROOT payload presented to a registered codec.
#[derive(Clone, Debug)]
pub struct KeyedObjectInfo {
    class_name: String,
    name: String,
    title: String,
    path: String,
    file_version: u32,
    key_len: u32,
    payload_offset: u64,
}

impl KeyedObjectInfo {
    pub(crate) fn new(
        class_name: impl Into<String>,
        name: impl Into<String>,
        title: impl Into<String>,
        path: impl Into<String>,
        file_version: u32,
        key_len: u32,
        payload_offset: u64,
    ) -> Self {
        Self {
            class_name: class_name.into(),
            name: name.into(),
            title: title.into(),
            path: path.into(),
            file_version,
            key_len,
            payload_offset,
        }
    }

    /// Returns the declared ROOT class name from the key header.
    #[must_use]
    pub fn class_name(&self) -> &str {
        &self.class_name
    }

    /// Returns the key name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the key title.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the canonical slash-separated key path.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the parsed ROOT file format version.
    #[must_use]
    pub fn file_version(&self) -> u32 {
        self.file_version
    }

    /// Returns the raw key header length in bytes.
    #[must_use]
    pub fn key_len(&self) -> u32 {
        self.key_len
    }

    /// Returns the absolute payload offset in the ROOT file image.
    #[must_use]
    pub fn payload_offset(&self) -> u64 {
        self.payload_offset
    }
}

/// Read-side hook for user-supplied keyed ROOT payload decoders.
///
/// This is the extension point for top-level keyed payloads that are not
/// adequately handled by the built-in keyed readers. It is intentionally
/// payload-oriented: the codec receives the raw key payload bytes together with
/// the parsed key metadata and returns a public [`crate::Object`].
pub trait RootKeyedObjectDecoder {
    /// The ROOT class name this keyed payload decoder handles.
    fn class_name(&self) -> &str;

    /// Decodes one keyed payload into a public ROOT object wrapper.
    fn decode_keyed_object(&self, payload: &[u8], info: &KeyedObjectInfo) -> Result<Object>;
}

/// Write-side hook for user-supplied keyed ROOT payload encoders.
///
/// This is the top-level keyed companion to [`RootObjectEncoder`]. It applies
/// to payload-backed keyed objects written through [`crate::File::write`] or
/// [`crate::DirectoryWriter::write`].
pub trait RootKeyedObjectEncoder {
    /// The ROOT class name this keyed payload encoder handles.
    fn class_name(&self) -> &str;

    /// Encodes one public ROOT object wrapper into the payload bytes stored
    /// under a `TKey`.
    fn encode_keyed_object(&self, object: &Object) -> Result<Vec<u8>>;
}

/// Public builder codec for keyed ROOT types that are written incrementally.
///
/// This is the streaming-keyed companion to [`RootKeyedObjectEncoder`]. It is
/// intended for keyed ROOT types such as `TTree` and `TDirectory` that are not
/// naturally written as one fully materialized payload.
pub trait RootKeyedBuilderCodec<T: Sized>: Sync {
    /// Writer returned when building this keyed type at the file root.
    type FileWriter<'a>
    where
        T: 'a;

    /// Writer returned when building this keyed type inside a directory.
    type DirectoryWriter<'a, 'b>
    where
        T: 'a,
        T: 'b,
        'b: 'a;

    /// The ROOT class name this builder codec produces.
    fn class_name(&self) -> &str;

    /// Starts a streaming writer for this keyed type at the file root.
    fn create_file_writer<'a>(
        &self,
        file: &'a mut crate::File,
        path: &str,
    ) -> Result<Self::FileWriter<'a>>;

    /// Starts a streaming writer for this keyed type inside a directory.
    fn create_directory_writer<'a, 'b>(
        &self,
        directory: &'a mut DirectoryWriter<'b>,
        path: &str,
    ) -> Result<Self::DirectoryWriter<'a, 'b>>;
}

/// Associates one keyed ROOT type with its streaming builder codec.
///
/// This is the type-side companion to [`RootKeyedBuilderCodec`]. Implementing
/// it allows `T` to participate in the generic `File::writer::<T>(...)` and
/// `DirectoryWriter::writer::<T>(...)` APIs through the blanket
/// [`crate::RootBuildable`] implementation.
pub trait HasRootKeyedBuilderCodec: Sized {
    /// Codec type used to create streaming writers for `Self`.
    type BuilderCodec: RootKeyedBuilderCodec<Self> + 'static;

    /// Returns the static keyed builder codec for this type.
    fn keyed_builder_codec() -> &'static Self::BuilderCodec;
}

pub(crate) struct ValueWriteContext<'a> {
    pub(crate) streamers: &'a StreamerRegistry,
    pub(crate) encoders: &'a [Rc<dyn RootObjectEncoder>],
    pub(crate) keyed_encoders: &'a [Rc<dyn RootKeyedObjectEncoder>],
}

pub(crate) struct BranchValueWriteContext<'a> {
    pub(crate) path: &'a Path,
    pub(crate) tree_name: &'a str,
    pub(crate) branch_name: &'a str,
    pub(crate) streamers: &'a StreamerRegistry,
    pub(crate) encoders: &'a [Rc<dyn RootObjectEncoder>],
}

pub(crate) trait RootValueCodec {
    fn encode_value_payload(&self, context: &ValueWriteContext<'_>) -> Result<Vec<u8>>;
}

pub(crate) trait BranchValueCodec: RootValueCodec {
    fn encode_branch_payload(&self, context: &BranchValueWriteContext<'_>) -> Result<Vec<u8>>;

    fn matches_branch_shape(&self, prototype: &Self) -> bool
    where
        Self: Sized;
}

pub(crate) trait KeyedRootCodec {
    fn encode_keyed_payload(&self, context: &ValueWriteContext<'_>) -> Result<Vec<u8>>;
}

impl<T> KeyedRootCodec for T
where
    T: RootValueCodec,
{
    fn encode_keyed_payload(&self, context: &ValueWriteContext<'_>) -> Result<Vec<u8>> {
        self.encode_value_payload(context)
    }
}

/// Shared user extension registry for custom ROOT schemas and codecs.
///
/// A `RootRegistry` can be cloned and reused across multiple files so the same
/// registered streamers, decoders, and encoders are available for reads and
/// writes without repeating setup on each [`crate::File`] handle.
#[derive(Clone, Default)]
pub struct RootRegistry {
    pub(crate) user_streamers: Rc<RefCell<StreamerRegistry>>,
    pub(crate) user_decoders: Rc<RefCell<Vec<Rc<dyn RootObjectDecoder>>>>,
    pub(crate) user_encoders: Rc<RefCell<Vec<Rc<dyn RootObjectEncoder>>>>,
    pub(crate) user_keyed_decoders: Rc<RefCell<Vec<Rc<dyn RootKeyedObjectDecoder>>>>,
    pub(crate) user_keyed_encoders: Rc<RefCell<Vec<Rc<dyn RootKeyedObjectEncoder>>>>,
}

impl RootRegistry {
    /// Creates an empty shared registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers one user-supplied class schema.
    pub fn register_streamer(&self, streamer: StreamerInfo) {
        self.user_streamers
            .borrow_mut()
            .register_schema(streamer.into_schema());
    }

    /// Registers several user-supplied class schemas.
    pub fn register_streamers<I>(&self, streamers: I)
    where
        I: IntoIterator<Item = StreamerInfo>,
    {
        for streamer in streamers {
            self.register_streamer(streamer);
        }
    }

    /// Registers one user-supplied custom object decoder.
    pub fn register_decoder<D>(&self, decoder: D)
    where
        D: RootObjectDecoder + 'static,
    {
        self.user_decoders.borrow_mut().push(Rc::new(decoder));
    }

    /// Registers one user-supplied custom object encoder.
    pub fn register_encoder<E>(&self, encoder: E)
    where
        E: RootObjectEncoder + 'static,
    {
        self.user_encoders.borrow_mut().push(Rc::new(encoder));
    }

    /// Registers one user-supplied keyed payload decoder.
    pub fn register_keyed_decoder<D>(&self, decoder: D)
    where
        D: RootKeyedObjectDecoder + 'static,
    {
        self.user_keyed_decoders.borrow_mut().push(Rc::new(decoder));
    }

    /// Registers one user-supplied keyed payload encoder.
    pub fn register_keyed_encoder<E>(&self, encoder: E)
    where
        E: RootKeyedObjectEncoder + 'static,
    {
        self.user_keyed_encoders.borrow_mut().push(Rc::new(encoder));
    }
}

impl fmt::Debug for RootRegistry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RootRegistry")
            .field("streamer_count", &self.user_streamers.borrow().len())
            .field("decoder_count", &self.user_decoders.borrow().len())
            .field("encoder_count", &self.user_encoders.borrow().len())
            .field(
                "keyed_decoder_count",
                &self.user_keyed_decoders.borrow().len(),
            )
            .field(
                "keyed_encoder_count",
                &self.user_keyed_encoders.borrow().len(),
            )
            .finish()
    }
}
