//! `froot` reads and writes CERN ROOT files without depending on the ROOT C++
//! runtime.
//!
//! The crate is intentionally being built in thin, testable layers. The first
//! implementation work focuses on opening ROOT files, validating the file
//! header, and establishing the public error model that higher-level readers
//! will reuse.

mod batch;
mod codec;
mod directory;
mod dynamic;
mod error;
mod file;
mod key;
mod keyed;
mod layout;
mod object;
mod plan;
mod raw;
mod rootio;
mod row;
mod selection;
mod source;
mod streamer;
mod support;
mod tree;
mod value;
mod writer;

pub use crate::batch::{Batch, BatchIter, Column, JaggedColumn, JaggedRow, StringColumn};
pub use crate::codec::{
    HasRootKeyedBuilderCodec, KeyedObjectInfo, RootKeyedBuilderCodec, RootKeyedObjectDecoder,
    RootKeyedObjectEncoder, RootObjectDecoder, RootObjectEncoder, RootRegistry,
};
pub use crate::directory::{Directory, DirectoryWriter};
pub use crate::dynamic::{
    DynamicField, DynamicFieldValue, DynamicObject, DynamicValue, FromDynamicObject,
    ToDynamicObject,
};
pub use crate::error::{
    Error, ErrorContext, ExpectedType, FormatErrorKind, FoundType, Result, UnsupportedKind,
};
pub use crate::file::File;
pub use crate::key::Key;
pub use crate::object::{FromRootObject, NamedObject, Object, ToBranchValue, ToRootObject};
pub use crate::plan::{PlannedBatch, PlannedBatches, SelectionPlan};
pub use crate::row::{FromEntry, Rows};
pub use crate::selection::{Entry, Selection, SliceItem};
pub use crate::streamer::{StreamerElement, StreamerElementKind, StreamerInfo};
pub use crate::support::{ClassSupport, SupportMode, UnsupportedSupportReason};
pub use crate::tree::{
    Branch, BranchItem, BranchIter, BranchKind, ClonesBranchIter, Jagged, JaggedBranchIter,
    JaggedBranchType, ObjectBranchIter, PrimitiveKind, StringKind, Tree, TreeBranchType, TreeEntry,
    TreeWriter, jagged,
};
pub use crate::value::{
    ClonesArrayObject, CollectionObject, ListObject, LorentzVectorObject, MapObject,
    ObjArrayObject, ObjStringObject, Vector3Object,
};
pub use crate::writer::RootBuildable;
