//! Public logical wrappers for supported ROOT object classes.
//!
//! These wrappers are version-independent views layered above the internal
//! `rootio` codec/streamer machinery.

pub(crate) mod builtin;
mod collection;
pub(crate) mod cursor;
pub(crate) mod decode;
pub(crate) mod dynamic;

pub(crate) use builtin::{decode_collection_object, decode_tclones_array, decode_tnamed};
pub use collection::{
    ClonesArrayObject, CollectionObject, ListObject, MapObject, ObjArrayObject, ObjStringObject,
};
