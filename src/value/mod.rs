//! Public logical wrappers for supported ROOT object classes.
//!
//! These wrappers are version-independent views layered above the internal
//! `rootio` codec/streamer machinery.

pub(crate) mod builtin;
mod collection;
pub(crate) mod decode;
pub(crate) mod dynamic;
pub(crate) mod keyed;
pub(crate) mod layout_decode;
pub mod physics;

pub use self::physics::{LorentzVectorObject, Vector3Object};
pub use collection::{
    ClonesArrayObject, CollectionObject, ListObject, MapObject, ObjArrayObject, ObjStringObject,
};
pub(crate) use keyed::decode_keyed_object;
