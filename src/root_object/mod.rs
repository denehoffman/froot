//! Public logical wrappers for supported ROOT object classes.
//!
//! These wrappers are version-independent views layered above the internal
//! `rootio` codec/streamer machinery.

mod collection;
pub(crate) mod decode;

pub use collection::{
    ClonesArrayObject, CollectionObject, ListObject, MapObject, ObjArrayObject, ObjStringObject,
};
