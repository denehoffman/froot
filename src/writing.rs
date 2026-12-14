//! File creation, publication, durability and output errors.
//!
//! Use [`create`] and [`PathWriter`] for paths. For an existing writable
//! destination, use [`MultiFileWriter`] for multiple keys or [`FileWriter`]
//! for a single target. Dataset declarations live in [`tree`](crate::tree)
//! and [`rntuple`](crate::rntuple).

pub use crate::writer::{
    Aborted, DatasetHandle, DirectoryHandle, Durability, FileWriter, Finished, KeyCopyOptions,
    KeyCycle, MultiFileWriter, MultiFinished, ObjectHandle, PathAborted, PathFinished,
    PathWriteError, PathWriteOptions, PathWriteProgress, PathWriter, ReplacePolicy,
    WritableDirectory, WriteCompression, WriteError, WriteFailure, WriteOptions, WriteProgress,
    WriteStage, WriterState, create,
};
