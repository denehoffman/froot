//! Read and write CERN ROOT files from Rust.
//!
//! Open a file with [`RootFile`], look up a key through [`Directory`], and
//! prepare a field of a [`TTree`] or [`RNTuple`] for batched reading. A
//! returned [`EventBatch`] owns its decoded values and supports both dynamic
//! column access and typed application views.
//!
//! Use [`FileWriter`] or [`RNTupleWriter`] for a single dataset,
//! [`MultiFileWriter`] for mixed files, or [`PathWriter`] to publish a
//! finalized file at a filesystem path.
//!
//! The source checkout's `docs/guide/README.md` has setup and walkthroughs.
//! The `docs/reference/README.md` index covers compatibility, codecs,
//! mappings, and I/O guarantees.

#[cfg(doctest)]
mod guide_examples {
    #[doc = include_str!("../README.md")]
    mod quick_start {}
    #[doc = include_str!("../docs/guide/reading.md")]
    mod reading {}
    #[doc = include_str!("../docs/guide/writing.md")]
    mod writing {}
    #[doc = include_str!("../docs/reference/mappings.md")]
    mod mappings {}
    #[doc = include_str!("../docs/reference/objects.md")]
    mod objects {}
    #[doc = include_str!("../docs/reference/rntuple.md")]
    mod rntuple {}
}

mod batch;
#[cfg(doctest)]
#[doc = include_str!("../docs/book/guide/iteration.md")]
mod iteration_examples {}
mod cancellation;
mod capacity;
mod compression;
mod container;
mod error;
mod everyday;
pub mod io;
mod mapping;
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
    BatchReader, Batches, ObjectAvailability, PreparedProjection, PreparedRead, ProjectionBatches,
    ProjectionReader, ReadBranch, ReadExplanation, TTree, TreeBatch, TreeBatches, TreeBranch,
    TreeSelection, UnavailableUserObject, UserInfo, UserInfoEntry,
};
#[doc(hidden)]
pub use writer::PathObjectInput;
pub use writer::{
    Aborted, CountedBranch, CountedTreeWriter, CountedValues, DatasetHandle, DirectoryHandle,
    Durability, FileWriter, Finished, FixedLeaf, KeyCopyOptions, KeyCycle, LeafValues,
    MultiFileWriter, MultiFinished, NamedLeaf, NamedObject, ObjectHandle, PathAborted,
    PathFinished, PathWriteError, PathWriteOptions, PathWriteProgress, PathWriter,
    RNTupleFieldTarget, RNTupleHandle, RNTupleInput, RNTupleSkim, RNTupleVariantTag,
    RNTupleWriteField, RNTupleWriteOptions, RNTupleWriteTarget, RNTupleWriter, ReplacePolicy,
    TreeSkim, TreeWriteTarget, UserInfoBuilder, UserInfoProperties, UserInfoTarget,
    WritableDirectory, WriteCompression, WriteError, WriteFailure, WriteOptions, WriteProgress,
    WriteStage, WriterInput, WriterInputMapping, WriterState, create,
};
pub use writer::{TObjString, Th1D};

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
