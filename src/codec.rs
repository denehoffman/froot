use std::cell::RefCell;
use std::fmt;
use std::path::Path;
use std::rc::Rc;

use crate::Result;
use crate::dynamic::DynamicObject;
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

pub(crate) struct ValueWriteContext<'a> {
    pub(crate) streamers: &'a StreamerRegistry,
    pub(crate) encoders: &'a [Rc<dyn RootObjectEncoder>],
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

pub(crate) trait KeyedBuilderCodec: Sized {
    type FileWriter<'a>
    where
        Self: 'a;

    type DirectoryWriter<'a, 'b>
    where
        Self: 'a,
        Self: 'b,
        'b: 'a;

    fn create_keyed_file_writer<'a>(
        file: &'a mut crate::File,
        path: &str,
    ) -> Result<Self::FileWriter<'a>>;

    fn create_keyed_directory_writer<'a, 'b>(
        directory: &'a mut crate::writer::DirectoryWriter<'b>,
        path: &str,
    ) -> Result<Self::DirectoryWriter<'a, 'b>>;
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
}

impl fmt::Debug for RootRegistry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RootRegistry")
            .field("streamer_count", &self.user_streamers.borrow().len())
            .field("decoder_count", &self.user_decoders.borrow().len())
            .field("encoder_count", &self.user_encoders.borrow().len())
            .finish()
    }
}
