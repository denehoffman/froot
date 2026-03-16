//! Public logical wrappers for supported ROOT object classes.
//!
//! These wrappers are version-independent views layered above the internal
//! `rootio` codec/streamer machinery.

pub(crate) mod builtin;
mod collection;
pub(crate) mod decode;
pub(crate) mod dynamic;
pub(crate) mod layout_decode;
pub mod physics;
pub(crate) mod top_level;

pub use self::physics::{LorentzVectorObject, Vector3Object};
pub(crate) use builtin::decode_tree_payload;
pub use collection::{
    ClonesArrayObject, CollectionObject, ListObject, MapObject, ObjArrayObject, ObjStringObject,
};
pub(crate) use top_level::TopLevelObjectPlan;
