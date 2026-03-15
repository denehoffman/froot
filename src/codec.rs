use crate::Result;
use crate::dynamic::DynamicObject;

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
