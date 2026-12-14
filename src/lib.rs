//! Read and write CERN ROOT files from Rust.
//!
//! Use [`open`] to read a local ROOT file. Get a [`TTree`] or [`RNTuple`]
//! by name and iterate over its rows, one branch or field, or aligned
//! batches. Use [`Directory`] to navigate nested keys and read named objects.
//!
//! Use [`create`] to skim entries into a fresh file or write named objects,
//! then publish it with [`PathWriter::finish`].
//!
//! The source checkout's `docs/book/guide/README.md` has setup and walkthroughs.
//! The `docs/book/reference/README.md` index covers compatibility, codecs,
//! mappings, and I/O guarantees.

#[cfg(doctest)]
mod guide_examples {
    #[doc = include_str!("../README.md")]
    mod quick_start {}
    #[doc = include_str!("../docs/book/guide/reading.md")]
    mod reading {}
    #[doc = include_str!("../docs/book/guide/iteration.md")]
    mod iteration {}
    #[doc = include_str!("../docs/book/guide/writing.md")]
    mod writing {}
    #[doc = include_str!("../docs/book/reference/mappings.md")]
    mod mappings {}
    #[doc = include_str!("../docs/book/reference/objects.md")]
    mod objects {}
    #[doc = include_str!("../docs/book/reference/rntuple.md")]
    mod rntuple {}
}

mod batch;
mod cancellation;
mod capacity;
mod compression;
mod container;
mod error;
mod everyday;
pub mod io;
mod mapping;
pub mod objects;
mod parallel;
mod resources;
mod rntuple;
mod schema;
mod strings;
mod ttree;
mod vector;
mod writer;

pub use batch::{
    Column, EventBatch, EventRow, FixedArrayColumns, FixedArrayView, PrimitiveSequenceColumns,
    PrimitiveSequenceView,
};
pub use cancellation::CancellationToken;
pub use container::{Directory, KeyCatalog, KeyDescriptor, Keys, RootFile, open};
pub use error::{Error, ErrorKind, ReadContext};
pub use everyday::{Rows, Scalar, ScalarBatch, ScalarValues, ScanRow};
pub use mapping::{EventMapping, PreparedMapping, TypedBatch, TypedRows};
pub use objects::{NamedObject, TObjString, Th1D, UserInfoProperties};
pub use parallel::ParallelOptions;
pub use resources::{
    Accounting, BudgetBasis, BudgetBuffer, CapacityBasis, CgroupKind, MemoryBudget, ReadOptions,
    Reservation,
};
pub use rntuple::{
    RNTuple, RNTupleAliasColumn, RNTupleAttributeBatch, RNTupleAttributeMatch,
    RNTupleAttributeQuery, RNTupleAttributeReader, RNTupleAttributeRelation, RNTupleAttributeSet,
    RNTupleAttributeSetDescriptor, RNTupleBatch, RNTupleBatchReader, RNTupleBatches,
    RNTupleCapabilities, RNTupleClusterGroup, RNTupleColumnId, RNTupleEntryRange,
    RNTupleEnvelopeExtent, RNTupleField, RNTupleFieldId, RNTupleFieldRole, RNTupleFieldScan,
    RNTuplePhysicalColumn, RNTuplePreparedRead, RNTupleSelection, RNTupleStreamedClass,
    RNTupleVersion,
};
pub use schema::{FieldHandle, MetadataClass, PrimitiveType, Schema, Shape};
pub use strings::StringEncoding;
pub use ttree::{
    BatchReader, Batches, BranchInfo, ObjectAvailability, PreparedProjection, PreparedRead,
    ProjectionBatches, ProjectionReader, ReadBranch, ReadExplanation, TTree, TreeBatch,
    TreeBatches, TreeBranch, TreeSelection, UnavailableUserObject, UserInfo, UserInfoEntry,
    UserInfoStringElement, UserInfoStringList, UserInfoStringListMap, UserInfoStringListPair,
    UserInfoStringMap, UserInfoStringPair, UserInfoValue,
};
#[doc(hidden)]
pub use writer::PathObjectInput;
pub use writer::{
    Aborted, CountedBranch, CountedTreeWriter, CountedValues, DatasetHandle, DirectoryHandle,
    Durability, FileWriter, Finished, FixedLeaf, KeyCopyOptions, KeyCycle, LeafValues,
    MultiFileWriter, MultiFinished, NamedLeaf, ObjectHandle, PathAborted, PathFinished,
    PathWriteError, PathWriteOptions, PathWriteProgress, PathWriter, RNTupleFieldTarget,
    RNTupleHandle, RNTupleInput, RNTupleSkim, RNTupleVariantTag, RNTupleWriteField,
    RNTupleWriteOptions, RNTupleWriteTarget, RNTupleWriter, ReplacePolicy, TreeBranchTarget,
    TreeBranchValues, TreeSkim, TreeWriteTarget, UserInfoBuilder, UserInfoTarget,
    WritableDirectory, WriteCompression, WriteError, WriteFailure, WriteOptions, WriteProgress,
    WriteStage, WriterInput, WriterInputMapping, WriterState, create,
};

mod decoder;
mod encoder;
mod leaf;
mod primitive;
mod value;
mod wire;
pub use decoder::*;
pub use encoder::*;
pub use primitive::{FieldValues, PrimitiveSlice, ScalarValue};
pub use schema::{FieldType, Fields, RecordField};
pub use value::{
    BytesColumns, ChoiceColumns, ChoiceValue, LoadedObject, OptionalColumns, RecordBuilder,
    RecordColumns, RecordView, SequenceBuilder, SequenceColumns, SequenceView, ValueMapping,
};
