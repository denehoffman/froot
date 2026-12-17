mod staging;

use super::{
    DatasetHandle, DirectoryHandle, Durability, KeyCopyOptions, KeyCycle, LeafValues,
    MultiFileWriter, MultiFinished, ObjectHandle, RNTupleHandle, RNTupleInput, RNTupleWriteField,
    RNTupleWriteTarget, TreeBranchTarget, TreeBranchValues, TreeWriteTarget, UserInfoBuilder,
    WriteError, WriteOptions, WriteProgress, WriteStage, WriterInput, WriterInputMapping,
    WriterState,
};
use crate::{
    Accounting, EncodeTarget, EncoderRegistry, Error, ErrorKind, KeyDescriptor, LoadedObject,
    MemoryBudget, PreparedEncoder, PrimitiveSlice, PrimitiveType, RecordColumns, RecordView,
    Schema, UserInfo, cancellation,
};
use staging::{Staging, StagingFile};
use std::{
    fmt, io,
    path::{Path, PathBuf},
};

/// Controls publication at the requested final pathname.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ReplacePolicy {
    #[default]
    RefuseExisting,
    ReplaceExisting,
}

/// Path publication options in addition to the file writer's configuration.
pub struct PathWriteOptions {
    write: WriteOptions,
    replace: ReplacePolicy,
    retain_staging: bool,
}

impl PathWriteOptions {
    pub fn new(write: WriteOptions) -> Self {
        Self {
            write,
            replace: ReplacePolicy::default(),
            retain_staging: false,
        }
    }

    pub fn with_replace_policy(mut self, replace: ReplacePolicy) -> Self {
        self.replace = replace;
        self
    }

    /// Keep an owned staging file after explicit abort or failure before publication.
    pub fn with_retained_staging(mut self) -> Self {
        self.retain_staging = true;
        self
    }
}

impl From<WriteOptions> for PathWriteOptions {
    fn from(options: WriteOptions) -> Self {
        Self::new(options)
    }
}

/// File completion, pathname publication, and directory sync are separate stages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathWriteProgress {
    pub write: WriteProgress,
    published: bool,
    directory_synced: bool,
}

impl PathWriteProgress {
    fn new(write: WriteProgress) -> Self {
        Self {
            write,
            published: false,
            directory_synced: false,
        }
    }

    pub fn path_published(self) -> bool {
        self.published
    }

    pub fn directory_synced(self) -> bool {
        self.directory_synced
    }
}

/// A path error with the underlying write or filesystem cause and any staging
/// pathname left for inspection.
#[derive(Debug)]
pub struct PathWriteError {
    /// Requested target, resolved against its parent once staging exists.
    pub path: PathBuf,
    pub error: Box<WriteError>,
    pub progress: PathWriteProgress,
    pub staging_path: Option<PathBuf>,
    /// A secondary cleanup failure while handling the primary error.
    pub cleanup_error: Option<io::Error>,
}

impl fmt::Display for PathWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.error)
    }
}

impl std::error::Error for PathWriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.error.as_ref())
    }
}

/// Receipt for a completed and published ROOT file.
pub struct PathFinished {
    pub progress: PathWriteProgress,
    file: MultiFinished<()>,
}

impl PathFinished {
    pub fn extent(&self) -> u64 {
        self.file.extent
    }

    pub fn file_version(&self) -> u32 {
        self.file.file_version
    }

    pub fn entries(&self, dataset: &DatasetHandle) -> Result<u64, Error> {
        self.file.entries(dataset)
    }

    pub fn rntuple_entries(&self, dataset: &RNTupleHandle) -> Result<u64, Error> {
        self.file.rntuple_entries(dataset)
    }
}

/// Receipt for an explicitly abandoned path writer.
#[derive(Debug)]
pub struct PathAborted {
    pub path: PathBuf,
    pub progress: PathWriteProgress,
    pub staging_path: Option<PathBuf>,
}

/// Writes a ROOT file to a temporary file beside its destination.
///
/// Call [`finish`](Self::finish) to publish the file. Dropping an unfinished
/// writer attempts to remove the temporary file. Use [`abort`](Self::abort)
/// to receive cleanup errors.
pub struct PathWriter {
    writer: MultiFileWriter<StagingFile>,
    staging: Staging,
    replace: ReplacePolicy,
    retain_staging: bool,
    durability: Durability,
}

/// Create a local ROOT file with automatic memory limits and raw storage.
///
/// Call [`PathWriter::finish`] to publish it. If the destination already exists
/// at publication time, the existing file stays intact. To choose compression
/// or allow replacement, use [`PathWriter::create`].
pub fn create(path: impl AsRef<Path>) -> Result<PathWriter, PathWriteError> {
    PathWriter::create(
        path,
        WriteOptions::automatic(1024).expect("valid default basket target"),
    )
}

/// An existing directory in an open path writer. Navigation and dataset
/// creation transfer the borrow to the returned handle. Use
/// [`reborrow`](Self::reborrow) to keep the original directory handle.
pub struct WritableDirectory<'a> {
    writer: &'a mut PathWriter,
    directory: DirectoryHandle,
}

impl<'a> WritableDirectory<'a> {
    /// Write a typed named object in this directory.
    pub fn write_object<T: crate::NamedObject>(
        &mut self,
        name: impl AsRef<[u8]>,
        value: &T,
    ) -> Result<(), WriteError> {
        self.writer
            .writer
            .write_named_object(&self.directory, name.as_ref(), value)
    }

    /// Open an existing child directory by its literal stored name.
    pub fn directory(mut self, name: impl AsRef<[u8]>) -> Result<Self, WriteError> {
        self.directory = self
            .writer
            .writer
            .find_directory(&self.directory, name.as_ref())?;
        Ok(self)
    }

    /// Declare a new child directory in the open output file.
    pub fn create_directory(mut self, name: impl AsRef<[u8]>) -> Result<Self, WriteError> {
        self.directory = self.writer.add_directory(&self.directory, name.as_ref())?;
        Ok(self)
    }

    /// Borrow this directory again for an operation that consumes its handle.
    pub fn reborrow(&mut self) -> WritableDirectory<'_> {
        WritableDirectory {
            writer: self.writer,
            directory: self.directory.clone(),
        }
    }

    /// Declare a TTree in this directory from the source schema.
    pub fn create_tree(
        self,
        name: impl AsRef<[u8]>,
        schema: &Schema,
    ) -> Result<TreeSkim<'a>, WriteError> {
        self.writer
            .create_tree_in(&self.directory, name.as_ref(), schema)
    }

    /// Create a tree in this directory using explicit encoders for unsplit object branches.
    /// A branch stores only a class name. Register exactly one output version per class.
    pub fn create_tree_with_registry(
        self,
        name: impl AsRef<[u8]>,
        schema: &Schema,
        registry: &crate::EncoderRegistry,
    ) -> Result<TreeSkim<'a>, WriteError> {
        let dataset = self.writer.writer.add_schema_tree_with_registry(
            &self.directory,
            name.as_ref(),
            schema,
            registry,
        )?;
        Ok(TreeSkim {
            writer: self.writer,
            dataset,
        })
    }

    /// Declare a TTree with independent scalar branches in this directory.
    pub fn create_scalar_tree(
        self,
        name: impl AsRef<[u8]>,
        branches: &[(impl AsRef<[u8]>, PrimitiveType)],
    ) -> Result<TreeSkim<'a>, WriteError> {
        self.writer
            .create_scalar_tree_in(&self.directory, name.as_ref(), branches)
    }

    /// Declare scalar, counted, and object branches in this directory.
    pub fn create_tree_from_branches(
        self,
        name: impl AsRef<[u8]>,
        branches: &[(impl AsRef<[u8]>, TreeBranchTarget<'_>)],
    ) -> Result<TreeSkim<'a>, WriteError> {
        self.writer
            .create_tree_from_branches_in(&self.directory, name.as_ref(), branches)
    }

    /// Declare an RNTuple in this directory from the source schema.
    pub fn create_rntuple(
        self,
        name: impl AsRef<[u8]>,
        schema: &Schema,
    ) -> Result<RNTupleSkim<'a>, WriteError> {
        self.writer
            .create_rntuple_in(&self.directory, name.as_ref(), schema)
    }
}

/// Write rows or columns to one TTree. Finish the file with [`PathWriter::finish`].
pub struct TreeSkim<'a> {
    writer: &'a mut PathWriter,
    dataset: DatasetHandle,
}

/// Write rows to one RNTuple. Finish the file with [`PathWriter::finish`].
pub struct RNTupleSkim<'a> {
    writer: &'a mut PathWriter,
    dataset: RNTupleHandle,
}

impl RNTupleSkim<'_> {
    /// Append a complete row. Fields can arrive in a different order if their
    /// names, types and shapes match the declared schema.
    pub fn append(&mut self, row: &crate::ScanRow) -> Result<(), WriteError> {
        self.writer.writer.append_rntuple_row(&self.dataset, row)
    }
}

impl TreeSkim<'_> {
    /// Set or replace the tree's UserInfo, or clear it with `None`.
    pub fn set_user_info(&mut self, input: Option<&UserInfoBuilder<'_>>) -> Result<(), WriteError> {
        self.writer.writer.set_user_info(&self.dataset, input)
    }

    /// Re-encode a supported UserInfo list with fresh ROOT references.
    pub fn copy_user_info(&mut self, source: &UserInfo) -> Result<(), WriteError> {
        self.writer
            .writer
            .copy_user_info(&self.dataset, Some(source), &EncoderRegistry::standard())
    }

    /// Copy selected UserInfo links in the supplied order, preserving shared targets.
    pub fn copy_user_info_selected(
        &mut self,
        source: &UserInfo,
        positions: &[usize],
    ) -> Result<(), WriteError> {
        self.writer.writer.copy_user_info_selected(
            &self.dataset,
            source,
            positions,
            &EncoderRegistry::standard(),
        )
    }

    /// Append a complete row. Branches can arrive in a different order if their
    /// names, types and shapes match the declared schema.
    pub fn append(&mut self, row: &impl crate::TreeRow) -> Result<(), WriteError> {
        self.writer.writer.append_tree_row(&self.dataset, row)
    }

    /// Append equally sized scalar slices in branch declaration order.
    pub fn append_columns(&mut self, columns: &[PrimitiveSlice<'_>]) -> Result<(), WriteError> {
        self.writer
            .writer
            .append_scalar_columns(&self.dataset, columns)
    }

    /// Append aligned scalar, counted and object columns in branch declaration order.
    pub fn append_branch_columns(
        &mut self,
        columns: &[TreeBranchValues<'_>],
    ) -> Result<(), WriteError> {
        self.writer
            .writer
            .append_branch_columns(&self.dataset, columns)
    }
}

impl PathWriter {
    /// Select an existing child of the output root directory.
    pub fn directory(
        &mut self,
        name: impl AsRef<[u8]>,
    ) -> Result<WritableDirectory<'_>, WriteError> {
        let directory = self.writer.find_directory(&self.root(), name.as_ref())?;
        Ok(WritableDirectory {
            writer: self,
            directory,
        })
    }

    /// Declare a new child of the output root directory.
    pub fn create_directory(
        &mut self,
        name: impl AsRef<[u8]>,
    ) -> Result<WritableDirectory<'_>, WriteError> {
        let directory = self.add_directory(&self.root(), name.as_ref())?;
        Ok(WritableDirectory {
            writer: self,
            directory,
        })
    }

    /// Create an RNTuple from the source's main fields. Linked attributes
    /// need a separate entry mapping when filtering rows.
    ///
    /// ```no_run
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let input = froot::open("run.root")?;
    /// let source = input.rntuple("hits")?;
    /// let mut output = froot::create("skim.root")?;
    /// let mut skim = output.create_rntuple("hits", source.schema())?;
    /// for row in source.rows()? {
    ///     let row = row?;
    ///     if row.get::<i32>("event")? > 10 {
    ///         skim.append(&row)?;
    ///     }
    /// }
    /// output.finish()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn create_rntuple(
        &mut self,
        name: impl AsRef<[u8]>,
        schema: &Schema,
    ) -> Result<RNTupleSkim<'_>, WriteError> {
        self.create_rntuple_in(&self.root(), name.as_ref(), schema)
    }

    pub(crate) fn create_rntuple_in(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        schema: &Schema,
    ) -> Result<RNTupleSkim<'_>, WriteError> {
        let dataset = self.writer.add_schema_rntuple(directory, name, schema)?;
        Ok(RNTupleSkim {
            writer: self,
            dataset,
        })
    }

    /// Create a TTree from an input tree or selection.
    ///
    /// Append whole rows with [`TreeSkim::append`]. The schema can include scalars,
    /// fixed and counted arrays, and supported unsplit object branches. Declare
    /// counters before their arrays. Schemas read from `TNtuple` and `TNtupleD`
    /// preserve those classes. Copy metadata separately with
    /// [`TreeSkim::copy_user_info`].
    ///
    /// ```no_run
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let input = froot::open("run.root")?;
    /// let source = input.tree("events")?;
    /// let mut output = froot::create("skim.root")?;
    /// let mut skim = output.create_tree("events", source.schema())?;
    /// for row in source.rows()? {
    ///     let row = row?;
    ///     if row.get::<f64>("energy")? > 10.0 {
    ///         skim.append(&row)?;
    ///     }
    /// }
    /// output.finish()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn create_tree(
        &mut self,
        name: impl AsRef<[u8]>,
        schema: &Schema,
    ) -> Result<TreeSkim<'_>, WriteError> {
        self.create_tree_in(&self.root(), name.as_ref(), schema)
    }

    pub(crate) fn create_tree_in(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        schema: &Schema,
    ) -> Result<TreeSkim<'_>, WriteError> {
        let dataset = self.writer.add_schema_tree(directory, name, schema)?;
        Ok(TreeSkim {
            writer: self,
            dataset,
        })
    }

    /// Create a tree using explicit encoders for unsplit object branches.
    /// A branch stores only a class name. Register exactly one output version per class.
    pub fn create_tree_with_registry(
        &mut self,
        name: impl AsRef<[u8]>,
        schema: &Schema,
        registry: &crate::EncoderRegistry,
    ) -> Result<TreeSkim<'_>, WriteError> {
        let dataset = self.writer.add_schema_tree_with_registry(
            &self.root(),
            name.as_ref(),
            schema,
            registry,
        )?;
        Ok(TreeSkim {
            writer: self,
            dataset,
        })
    }

    /// Declare independent scalar branches for borrowed column batches.
    ///
    /// Entries follow the order of the supplied values. The declared
    /// branches are present even when no entries are appended.
    pub fn create_scalar_tree(
        &mut self,
        name: impl AsRef<[u8]>,
        branches: &[(impl AsRef<[u8]>, PrimitiveType)],
    ) -> Result<TreeSkim<'_>, WriteError> {
        self.create_scalar_tree_in(&self.root(), name.as_ref(), branches)
    }

    fn create_scalar_tree_in(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        branches: &[(impl AsRef<[u8]>, PrimitiveType)],
    ) -> Result<TreeSkim<'_>, WriteError> {
        let dataset = self
            .writer
            .add_scalar_columns_tree(directory, name, branches)?;
        Ok(TreeSkim {
            writer: self,
            dataset,
        })
    }

    /// Declare scalar, counted, and object branches, with each counter preceding its dependents.
    pub fn create_tree_from_branches(
        &mut self,
        name: impl AsRef<[u8]>,
        branches: &[(impl AsRef<[u8]>, TreeBranchTarget<'_>)],
    ) -> Result<TreeSkim<'_>, WriteError> {
        self.create_tree_from_branches_in(&self.root(), name.as_ref(), branches)
    }

    fn create_tree_from_branches_in(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        branches: &[(impl AsRef<[u8]>, TreeBranchTarget<'_>)],
    ) -> Result<TreeSkim<'_>, WriteError> {
        let dataset = self
            .writer
            .add_tree_from_branches(directory, name, branches)?;
        Ok(TreeSkim {
            writer: self,
            dataset,
        })
    }

    /// Start a new file using the supplied write and publication options.
    pub fn create(
        path: impl AsRef<Path>,
        options: impl Into<PathWriteOptions>,
    ) -> Result<Self, PathWriteError> {
        let path = path.as_ref();
        let PathWriteOptions {
            mut write,
            replace,
            retain_staging,
        } = options.into();
        let progress = WriteProgress {
            stage: WriteStage::Untouched,
            accepted_entries: 0,
            extent: None,
        };
        let untouched = |error: Error| PathWriteError {
            path: path.to_path_buf(),
            error: Box::new(error.into()),
            progress: PathWriteProgress::new(progress),
            staging_path: None,
            cleanup_error: None,
        };
        cancellation::check(write.cancellation.as_ref(), "opening path destination", 0)
            .map_err(untouched)?;
        if !cfg!(any(unix, windows)) {
            return Err(untouched(Error::codec(
                ErrorKind::Unsupported,
                "atomic path output requires a Unix or Windows filesystem",
            )));
        }
        let durability = std::mem::take(&mut write.durability);
        let budget =
            crate::capacity::resolve(std::mem::take(&mut write.memory)).map_err(untouched)?;
        let mut staging =
            Staging::create(path, &budget, write.cancellation.clone()).map_err(untouched)?;
        staging.check_durability(durability).map_err(|error| {
            terminal_error(&mut staging, error.into(), progress, retain_staging)
        })?;
        let writer = MultiFileWriter::open(staging.file(), write, Some(budget), None).map_err(
            |failure| {
                terminal_error(
                    &mut staging,
                    failure.error,
                    failure.progress,
                    retain_staging,
                )
            },
        )?;
        Ok(Self {
            writer,
            staging,
            replace,
            retain_staging,
            durability,
        })
    }

    /// Absolute target resolved against the parent opened at creation.
    pub fn path(&self) -> &Path {
        self.staging.target()
    }

    pub fn root(&self) -> DirectoryHandle {
        self.writer.root()
    }

    pub fn state(&self) -> WriterState {
        self.writer.state()
    }

    pub fn accounting(&self) -> Accounting {
        self.writer.accounting()
    }

    pub fn memory_budget(&self) -> MemoryBudget {
        self.writer.memory_budget()
    }

    pub fn add_directory(
        &mut self,
        parent: &DirectoryHandle,
        name: &[u8],
    ) -> Result<DirectoryHandle, WriteError> {
        self.writer.add_directory(parent, name)
    }

    pub fn add_scalar_tree(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        branch: &[u8],
        scalar: PrimitiveType,
    ) -> Result<DatasetHandle, WriteError> {
        self.writer.add_scalar_tree(directory, name, branch, scalar)
    }

    /// Declare independent scalar branches and return their dataset handle.
    pub fn add_scalar_columns_tree(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        branches: &[(impl AsRef<[u8]>, PrimitiveType)],
    ) -> Result<DatasetHandle, WriteError> {
        self.writer
            .add_scalar_columns_tree(directory, name, branches)
    }

    pub fn add_tree(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        branch: &[u8],
        target: TreeWriteTarget<'_>,
    ) -> Result<DatasetHandle, WriteError> {
        self.writer.add_tree(directory, name, branch, target)
    }

    pub fn add_tree_with_cycle(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        branch: &[u8],
        target: TreeWriteTarget<'_>,
        cycle: KeyCycle,
    ) -> Result<DatasetHandle, WriteError> {
        self.writer
            .add_tree_with_cycle(directory, name, branch, target, cycle)
    }

    pub fn add_rntuple(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        target: RNTupleWriteTarget<'_>,
    ) -> Result<RNTupleHandle, WriteError> {
        self.writer.add_rntuple(directory, name, target)
    }

    pub fn add_rntuple_with_cycle(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        target: RNTupleWriteTarget<'_>,
        cycle: KeyCycle,
    ) -> Result<RNTupleHandle, WriteError> {
        self.writer
            .add_rntuple_with_cycle(directory, name, target, cycle)
    }

    pub fn rntuple_schema(&self, dataset: &RNTupleHandle) -> Result<&Schema, WriteError> {
        self.writer.rntuple_schema(dataset)
    }

    pub fn rntuple_entries(&self, dataset: &RNTupleHandle) -> Result<u64, WriteError> {
        self.writer.rntuple_entries(dataset)
    }

    pub fn append_rntuple(
        &mut self,
        dataset: &RNTupleHandle,
        input: &[RNTupleInput<'_>],
    ) -> Result<(), WriteError> {
        self.writer.append_rntuple(dataset, input)
    }

    pub fn create_rntuple_attribute_set(
        &mut self,
        dataset: &RNTupleHandle,
        name: &[u8],
        fields: &[RNTupleWriteField<'_>],
    ) -> Result<(), WriteError> {
        self.writer
            .create_rntuple_attribute_set(dataset, name, fields)
    }

    pub fn append_rntuple_attribute(
        &mut self,
        dataset: &RNTupleHandle,
        name: &[u8],
        start: u64,
        length: u64,
        input: &[RNTupleInput<'_>],
    ) -> Result<(), WriteError> {
        self.writer
            .append_rntuple_attribute(dataset, name, start, length, input)
    }

    pub fn flush_rntuple(&mut self, dataset: &RNTupleHandle) -> Result<(), WriteError> {
        self.writer.flush_rntuple(dataset)
    }

    pub fn add_object(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        target: EncodeTarget<'_>,
        registry: &EncoderRegistry,
    ) -> Result<ObjectHandle, WriteError> {
        self.writer.add_object(directory, name, target, registry)
    }

    pub fn add_object_with_cycle(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        target: EncodeTarget<'_>,
        registry: &EncoderRegistry,
        cycle: KeyCycle,
    ) -> Result<ObjectHandle, WriteError> {
        self.writer
            .add_object_with_cycle(directory, name, target, registry, cycle)
    }

    pub fn schema(&self, dataset: &DatasetHandle) -> Result<&Schema, WriteError> {
        self.writer.schema(dataset)
    }

    pub fn entries(&self, dataset: &DatasetHandle) -> Result<u64, WriteError> {
        self.writer.entries(dataset)
    }

    pub fn tree_encoder(
        &self,
        dataset: &DatasetHandle,
    ) -> Result<Option<&PreparedEncoder>, WriteError> {
        self.writer.tree_encoder(dataset)
    }

    pub fn object_encoder(&self, object: &ObjectHandle) -> Result<&PreparedEncoder, WriteError> {
        self.writer.object_encoder(object)
    }

    pub fn append_scalars(
        &mut self,
        dataset: &DatasetHandle,
        values: PrimitiveSlice<'_>,
    ) -> Result<(), WriteError> {
        self.writer.append_scalars(dataset, values)
    }

    /// Append aligned scalar columns in the tree's declaration order.
    pub fn append_scalar_columns(
        &mut self,
        dataset: &DatasetHandle,
        columns: &[PrimitiveSlice<'_>],
    ) -> Result<(), WriteError> {
        self.writer.append_scalar_columns(dataset, columns)
    }

    /// Set or replace a staged tree's UserInfo, or clear it with `None`.
    pub fn set_user_info(
        &mut self,
        dataset: &DatasetHandle,
        input: Option<&UserInfoBuilder<'_>>,
    ) -> Result<(), WriteError> {
        self.writer.set_user_info(dataset, input)
    }

    /// Attach UserInfo containing records bound through the supplied encoder registry.
    pub fn set_user_info_with_registry(
        &mut self,
        dataset: &DatasetHandle,
        input: Option<&UserInfoBuilder<'_>>,
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.writer
            .set_user_info_with_registry(dataset, input, registry)
    }

    /// Re-encode the source list with fresh ROOT references. `None` clears the list.
    pub fn copy_user_info(
        &mut self,
        dataset: &DatasetHandle,
        source: Option<&UserInfo>,
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.writer.copy_user_info(dataset, source, registry)
    }

    /// Copy only the given source link positions, in the supplied order.
    pub fn copy_user_info_selected(
        &mut self,
        dataset: &DatasetHandle,
        source: &UserInfo,
        positions: &[usize],
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.writer
            .copy_user_info_selected(dataset, source, positions, registry)
    }

    /// Re-encode an object into the staged file using its source key properties.
    pub fn copy_object(
        &mut self,
        directory: &DirectoryHandle,
        source: &KeyDescriptor<'_>,
        value: &LoadedObject,
        options: KeyCopyOptions<'_>,
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.writer
            .copy_object(directory, source, value, options, registry)
    }

    /// Append a mapping to a tree in the staged file.
    pub fn append_mapped(
        &mut self,
        dataset: &DatasetHandle,
        mapping: &(impl WriterInputMapping + ?Sized),
    ) -> Result<(), WriteError> {
        self.writer.append_mapped(dataset, mapping)
    }

    pub fn append_input(
        &mut self,
        dataset: &DatasetHandle,
        input: WriterInput<'_>,
    ) -> Result<(), WriteError> {
        self.writer.append_input(dataset, input)
    }

    pub fn append_leaflist(
        &mut self,
        dataset: &DatasetHandle,
        values: &[LeafValues<'_>],
    ) -> Result<(), WriteError> {
        self.writer.append_leaflist(dataset, values)
    }

    pub fn append_strings(
        &mut self,
        dataset: &DatasetHandle,
        values: &[&[u8]],
    ) -> Result<(), WriteError> {
        self.writer.append_strings(dataset, values)
    }

    pub fn append_records(
        &mut self,
        dataset: &DatasetHandle,
        rows: RecordColumns<'_>,
    ) -> Result<(), WriteError> {
        self.writer.append_records(dataset, rows)
    }

    /// Write a typed value under a literal name at the file root, or write a
    /// record to a handle declared with [`add_object`](Self::add_object).
    ///
    /// ```no_run
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let mut output = froot::create("notes.root")?;
    /// output.write_object("status", &froot::TObjString::new("passed"))?;
    /// output.finish()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn write_object<N, V>(&mut self, name: N, value: V) -> Result<(), WriteError>
    where
        (N, V): PathObjectInput,
    {
        object_input::Sealed::write((name, value), self)
    }

    pub fn write_string(&mut self, object: &ObjectHandle, value: &[u8]) -> Result<(), WriteError> {
        self.writer.write_string(object, value)
    }

    /// Write one tree's pending basket and release its buffer. The file stays open.
    pub fn flush_tree(&mut self, dataset: &DatasetHandle) -> Result<(), WriteError> {
        self.writer.flush_tree(dataset)
    }

    /// Emit one accepted staged object and release its encoded payload.
    pub fn flush_object(&mut self, object: &ObjectHandle) -> Result<(), WriteError> {
        self.writer.flush_object(object)
    }

    /// Flush pending data without publishing the file.
    pub fn flush(&mut self) -> Result<(), WriteError> {
        self.writer.flush()
    }

    /// Complete the ROOT file and publish it at the requested path.
    ///
    /// If a directory sync fails after publication, the file is already visible.
    /// Check the error's progress before retrying.
    pub fn finish(mut self) -> Result<PathFinished, PathWriteError> {
        let mut file = self.writer.finish().map_err(|failure| {
            terminal_error(
                &mut self.staging,
                failure.error,
                failure.progress,
                self.retain_staging,
            )
        })?;
        let mut progress = PathWriteProgress::new(file.progress);
        if self.durability != Durability::Flushed {
            self.staging.sync_file().map_err(|cause| {
                terminal_error(
                    &mut self.staging,
                    path_io("synchronizing completed ROOT file", cause).into(),
                    progress.write,
                    self.retain_staging,
                )
            })?;
            progress.write.stage = WriteStage::FileSynced;
        }
        if let Err(cause) = self.staging.publish(self.replace) {
            return Err(terminal_error(
                &mut self.staging,
                path_io("publishing completed ROOT file", cause).into(),
                progress.write,
                self.retain_staging,
            ));
        }
        progress.published = true;
        let cleanup_error = self.staging.close(false).err();
        if self.durability == Durability::Published {
            if let Err(cause) = self.staging.sync_directory() {
                return Err(path_failure(
                    &self.staging,
                    path_io("synchronizing published ROOT file directory", cause).into(),
                    progress,
                    cleanup_error,
                ));
            }
            progress.directory_synced = true;
        }
        if let Err(error) = self
            .staging
            .check_cancelled("completing published ROOT file")
        {
            return Err(path_failure(
                &self.staging,
                error.into(),
                progress,
                cleanup_error,
            ));
        }
        if let Some(cause) = cleanup_error {
            return Err(cleanup_failure(&self.staging, progress, cause));
        }
        file.progress = progress.write;
        Ok(PathFinished {
            progress,
            file: file.without_destination(),
        })
    }

    /// Abandon the file and report any error cleaning up the temporary path.
    pub fn abort(mut self) -> Result<PathAborted, PathWriteError> {
        let abandoned = self.writer.abort().map_err(|failure| {
            terminal_error(
                &mut self.staging,
                failure.error,
                failure.progress,
                self.retain_staging,
            )
        })?;
        let progress = PathWriteProgress::new(abandoned.progress);
        let staging_path = self
            .staging
            .close(self.retain_staging)
            .map_err(|cause| cleanup_failure(&self.staging, progress, cause))?;
        Ok(PathAborted {
            path: self.staging.target().to_path_buf(),
            progress,
            staging_path,
        })
    }
}

/// The supported argument pairs of [`PathWriter::write_object`].
#[doc(hidden)]
#[allow(private_bounds)]
pub trait PathObjectInput: object_input::Sealed {}

impl PathObjectInput for (&ObjectHandle, RecordView<'_>) {}
impl<N: AsRef<[u8]>, T: crate::NamedObject> PathObjectInput for (N, &T) {}

mod object_input {
    use super::{ObjectHandle, PathWriter, RecordView, WriteError};

    pub(super) trait Sealed {
        fn write(self, output: &mut PathWriter) -> Result<(), WriteError>;
    }

    impl Sealed for (&ObjectHandle, RecordView<'_>) {
        fn write(self, output: &mut PathWriter) -> Result<(), WriteError> {
            output.writer.write_object(self.0, self.1)
        }
    }

    impl<N: AsRef<[u8]>, T: crate::NamedObject> Sealed for (N, &T) {
        fn write(self, output: &mut PathWriter) -> Result<(), WriteError> {
            output
                .writer
                .write_named_object(&output.root(), self.0.as_ref(), self.1)
        }
    }
}

fn terminal_error(
    staging: &mut Staging,
    error: WriteError,
    write: WriteProgress,
    retain: bool,
) -> PathWriteError {
    let cleanup_error = staging.close(retain).err();
    path_failure(staging, error, PathWriteProgress::new(write), cleanup_error)
}

fn path_failure(
    staging: &Staging,
    error: WriteError,
    progress: PathWriteProgress,
    cleanup_error: Option<io::Error>,
) -> PathWriteError {
    PathWriteError {
        path: staging.target().to_path_buf(),
        error: Box::new(error),
        progress,
        staging_path: staging.staging_path(),
        cleanup_error,
    }
}

fn cleanup_failure(
    staging: &Staging,
    progress: PathWriteProgress,
    cause: io::Error,
) -> PathWriteError {
    path_failure(
        staging,
        path_io("cleaning private output staging file", cause).into(),
        progress,
        None,
    )
}

fn path_io(context: &'static str, cause: io::Error) -> Error {
    let unsupported = cause.kind() == io::ErrorKind::Unsupported;
    let mut error = Error::io(context, 0, 0, cause);
    if unsupported {
        error.kind = ErrorKind::Unsupported;
    }
    error
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
