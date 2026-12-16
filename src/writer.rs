mod builtin_metadata;
mod clones_metadata;
mod compressed;
mod counted;
pub use counted::{
    CountedBranch, CountedTreeWriter, CountedValues, TreeBranchTarget, TreeBranchValues,
};
mod encode;
mod fixed;
pub use fixed::{FixedLeaf, LeafValues};
mod input;
pub use input::{NamedLeaf, WriterInput, WriterInputMapping};
pub(crate) mod metadata;
mod multi;
pub use multi::{
    DatasetHandle, DirectoryHandle, KeyCopyOptions, KeyCycle, MultiFileWriter, MultiFinished,
    ObjectHandle, RNTupleHandle, TreeWriteTarget,
};
mod output;
mod path;
mod plan;
#[doc(hidden)]
pub use path::PathObjectInput;
pub use path::{
    PathAborted, PathFinished, PathWriteError, PathWriteOptions, PathWriteProgress, PathWriter,
    RNTupleSkim, ReplacePolicy, TreeSkim, WritableDirectory, create,
};
use plan::Plan;
mod physics_metadata;
mod rntuple;
pub use rntuple::{
    RNTupleFieldTarget, RNTupleInput, RNTupleVariantTag, RNTupleWriteField, RNTupleWriteOptions,
    RNTupleWriteTarget, RNTupleWriter,
};
mod strings;
mod user_info;
pub use user_info::{UserInfoBuilder, UserInfoTarget};
mod vector_metadata;
mod vectors;
use crate::resources::BudgetArray;
use crate::{
    Accounting, BudgetBuffer, CancellationToken, Error, ErrorKind, MemoryBudget, ParallelOptions,
    Reservation,
};
use compressed::{CompressedOutput, KeyBody, KeyRecord};
use encode::{BasketIndex, Encoder, Names};
use output::Output;
use std::{
    fmt,
    io::{self, Seek, SeekFrom, Write},
    ops::Deref,
    rc::Rc,
};

const BASKET_CAPACITY: &str = "basket payload capacity exceeds admitted width";

/// Memory limit, basket size, compression and durability for a new ROOT file.
///
/// Use [`automatic`](Self::automatic) to detect available memory or
/// [`new`](Self::new) to set a byte limit. Both take a target row count per
/// basket. A writer can close a basket early to stay within its budget.
pub struct WriteOptions {
    memory: crate::ReadOptions,
    basket_entries: usize,
    compression: WriteCompression,
    durability: Durability,
    cancellation: Option<CancellationToken>,
    parallel_compression: Option<ParallelOptions>,
}

/// Synchronization requested on successful finalization.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    #[default]
    Flushed,
    /// Synchronize the completed file's contents and metadata.
    FileSync,
    /// Synchronize the completed file and then its published directory entry.
    Published,
}

pub use crate::compression::WriteCompression;

fn open_compression(
    budget: &MemoryBudget,
    compression: WriteCompression,
    parallel: Option<ParallelOptions>,
) -> Result<Option<CompressedOutput>, Error> {
    match compression {
        WriteCompression::Raw if parallel.is_some() => Err(Error::codec(
            ErrorKind::Unsupported,
            "parallel compression requires compressed output",
        )),
        WriteCompression::Raw => Ok(None),
        setting => CompressedOutput::new(budget, setting, parallel).map(Some),
    }
}
impl WriteOptions {
    /// Limit the writer to `budget` bytes and aim for `basket_entries` rows per basket.
    pub fn new(budget: u64, basket_entries: usize) -> Result<Self, Error> {
        if budget == 0 || basket_entries == 0 || basket_entries > i32::MAX as usize / 4 {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "invalid writer budget or basket target",
                0,
                0,
            ));
        }
        Ok(Self {
            memory: crate::ReadOptions::with_budget(budget)?,
            basket_entries,
            compression: WriteCompression::Raw,
            durability: Durability::default(),
            cancellation: None,
            parallel_compression: None,
        })
    }
    /// Detect available memory when opening the writer. `basket_entries` sets the row target.
    pub fn automatic(basket_entries: usize) -> Result<Self, Error> {
        let mut options = Self::new(1, basket_entries)?;
        options.memory = crate::ReadOptions::default();
        Ok(options)
    }
    /// Choose compression for keys, baskets and pages. The default is raw storage.
    /// Opening the writer checks that the required Cargo feature is enabled.
    pub fn with_compression(mut self, compression: WriteCompression) -> Self {
        self.compression = compression;
        self
    }

    /// Choose which filesystem operations must succeed before finishing.
    pub fn with_durability(mut self, durability: Durability) -> Self {
        self.durability = durability;
        self
    }

    /// Observe this token while accepting input, finishing, and publishing.
    pub fn with_cancellation(mut self, token: CancellationToken) -> Self {
        self.cancellation = Some(token);
        self
    }

    /// Compress independently framed ROOT blocks with bounded workers.
    /// Encoding records and writing the destination stay on the caller thread.
    pub fn with_parallel_compression(mut self, parallel: ParallelOptions) -> Self {
        self.parallel_compression = Some(parallel);
        self
    }

    fn check_supplied_durability(&self, has_file_sync: bool) -> Result<(), Error> {
        check_supplied_durability(self.durability, has_file_sync)
    }
}

fn check_supplied_durability(durability: Durability, has_file_sync: bool) -> Result<(), Error> {
    match durability {
        Durability::Flushed => Ok(()),
        Durability::FileSync if has_file_sync => Ok(()),
        Durability::FileSync => Err(Error::codec(
            ErrorKind::Unsupported,
            "supplied destination requires an explicit file sync capability",
        )),
        Durability::Published => Err(Error::codec(
            ErrorKind::Unsupported,
            "durable publication requires a path writer",
        )),
    }
}
/// Whether a writer can accept more input or has entered a terminal failure state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriterState {
    Open,
    Failed,
}
/// The last output milestone reached by a writer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteStage {
    Untouched,
    Incomplete,
    Finalized,
    Flushed,
    FileSynced,
}
/// How far the writer got, including accepted entries and the known output extent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteProgress {
    pub stage: WriteStage,
    pub accepted_entries: u64,
    pub extent: Option<u64>,
}
/// The original write failure, preserved through subsequent operations.
#[derive(Clone)]
pub struct WriteError {
    error: Rc<Error>,
    schema: Option<crate::Schema>,
    progress: Option<WriteProgress>,
}
impl WriteError {
    pub fn schema(&self) -> Option<&crate::Schema> {
        self.schema.as_ref()
    }
    pub fn progress(&self) -> Option<WriteProgress> {
        self.progress
    }
}
impl fmt::Debug for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WriteError")
            .field("error", &self.error)
            .field("progress", &self.progress)
            .finish_non_exhaustive()
    }
}
impl Deref for WriteError {
    type Target = Error;
    fn deref(&self) -> &Error {
        &self.error
    }
}
impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)
    }
}
impl std::error::Error for WriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&*self.error)
    }
}
impl From<Error> for WriteError {
    fn from(error: Error) -> Self {
        Self {
            error: Rc::new(error),
            schema: None,
            progress: None,
        }
    }
}
/// A write error with its destination and the last confirmed progress.
pub struct WriteFailure<W> {
    pub destination: W,
    pub error: WriteError,
    pub progress: WriteProgress,
}
impl<W> fmt::Debug for WriteFailure<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WriteFailure")
            .field("error", &self.error)
            .field("progress", &self.progress)
            .finish_non_exhaustive()
    }
}
/// The finalized destination, output schema, entry count and achieved durability.
pub struct Finished<W> {
    pub destination: W,
    pub entries: u64,
    pub extent: u64,
    pub progress: WriteProgress,
    pub schema: crate::Schema,
    pub file_version: u32,
}
/// The recovered destination and progress when writing stops before publication.
pub struct Aborted<W> {
    pub destination: W,
    pub progress: WriteProgress,
}

/// One fixed-schema TTree or declared standalone object in a new supplied
/// destination. Drop releases resources and performs no I/O or finalization.
pub struct FileWriter<W> {
    destination: Option<Output<W>>,
    budget: MemoryBudget,
    tree: BudgetBuffer,
    field: BudgetBuffer,
    title: BudgetBuffer,
    schema: crate::Schema,
    pending: BudgetBuffer,
    used: usize,
    pending_rows: usize,
    offsets: BudgetArray<u32>,
    plan: Plan,
    compression: Option<CompressedOutput>,
    compression_settings: u32,
    user_info: Option<user_info::Snapshot>,
    info_bytes: Option<usize>,
    index: BudgetArray<BasketIndex>,
    baskets: usize,
    entries: u64,
    target: usize,
    extent: u64,
    coordinated_tail: Option<u64>,
    progress: WriteStage,
    failure: Option<WriteError>,
    _owner: Option<Reservation>,
    _finish: Reservation,
    _declarations: Reservation,
}
struct RecordTarget {
    encoder: crate::PreparedEncoder,
    standalone: bool,
    declarations: BudgetArray<Option<&'static metadata::Class>>,
}
struct RecordRequest<'a> {
    target: crate::EncodeTarget<'a>,
    registry: &'a crate::EncoderRegistry,
    standalone: bool,
}
#[derive(Clone, Copy)]
struct WriterConfig {
    basket_entries: usize,
    compression: WriteCompression,
}
enum TargetRequest<'a> {
    Scalar(crate::PrimitiveType),
    Record(RecordRequest<'a>),
    Fixed(&'a [FixedLeaf<'a>]),
    CString(usize),
    Skim(&'a crate::Schema, &'a crate::EncoderRegistry),
}
impl TargetRequest<'_> {
    fn key_class(&self) -> &[u8] {
        match self {
            Self::Record(request) if request.standalone => request.target.name,
            Self::Skim(schema, _) => crate::ttree::TreeClass::from_schema(schema).name(),
            _ => b"TTree",
        }
    }
}
impl<W: Write + Seek> FileWriter<W> {
    pub fn new(
        destination: W,
        tree: &[u8],
        field: &[u8],
        options: WriteOptions,
    ) -> Result<Self, WriteFailure<W>> {
        Self::new_scalar_tree(destination, tree, field, crate::PrimitiveType::I32, options)
    }
    /// Create a single-field TTree with an exact ordinary scalar target.
    pub fn new_scalar_tree(
        destination: W,
        tree: &[u8],
        field: &[u8],
        scalar: crate::PrimitiveType,
        options: WriteOptions,
    ) -> Result<Self, WriteFailure<W>> {
        Self::new_inner(
            destination,
            tree,
            field,
            options,
            TargetRequest::Scalar(scalar),
        )
    }
    /// Create one ordinary TTree leaf-list branch with fixed entry width.
    /// Leaf offsets and the on-disk row follow declaration order.
    pub fn new_leaflist_tree(
        destination: W,
        tree: &[u8],
        branch: &[u8],
        leaves: &[FixedLeaf<'_>],
        options: WriteOptions,
    ) -> Result<Self, WriteFailure<W>> {
        Self::new_inner(
            destination,
            tree,
            branch,
            options,
            TargetRequest::Fixed(leaves),
        )
    }
    pub fn new_record_tree(
        destination: W,
        tree: &[u8],
        field: &[u8],
        target: crate::EncodeTarget<'_>,
        registry: &crate::EncoderRegistry,
        options: WriteOptions,
    ) -> Result<Self, WriteFailure<W>> {
        Self::new_inner(
            destination,
            tree,
            field,
            options,
            TargetRequest::Record(RecordRequest {
                target,
                registry,
                standalone: false,
            }),
        )
    }
    pub fn new_object(
        destination: W,
        name: &[u8],
        target: crate::EncodeTarget<'_>,
        registry: &crate::EncoderRegistry,
        options: WriteOptions,
    ) -> Result<Self, WriteFailure<W>> {
        Self::new_inner(
            destination,
            name,
            name,
            options,
            TargetRequest::Record(RecordRequest {
                target,
                registry,
                standalone: true,
            }),
        )
    }
    fn new_inner(
        destination: W,
        tree: &[u8],
        field: &[u8],
        mut options: WriteOptions,
        request: TargetRequest<'_>,
    ) -> Result<Self, WriteFailure<W>> {
        let mut destination = Output::new(destination, options.cancellation.take());
        let untouched = WriteProgress {
            stage: WriteStage::Untouched,
            accepted_entries: 0,
            extent: None,
        };
        let config = WriterConfig {
            basket_entries: options.basket_entries,
            compression: options.compression,
        };
        let prepared = options
            .check_supplied_durability(false)
            .and_then(|()| check_empty(&mut destination))
            .and_then(|()| destination.check("opening supplied destination", 0))
            .and_then(|()| crate::capacity::resolve(options.memory))
            .and_then(|budget| {
                let owner = budget.reserve(
                    (std::mem::size_of::<Self>() - std::mem::size_of::<Option<W>>()) as u64,
                )?;
                let mut writer =
                    Self::prepare_target(tree, field, budget, config, request, Some(owner))?;
                writer.compression = open_compression(
                    &writer.budget,
                    config.compression,
                    options.parallel_compression,
                )?;
                writer.admit_initial_output()?;
                Ok(writer)
            });
        let mut writer = match prepared {
            Ok(writer) => writer,
            Err(error) => {
                return Err(WriteFailure {
                    destination: destination.into_inner(),
                    error: error.into(),
                    progress: untouched,
                });
            }
        };
        writer.destination = Some(destination);
        let result = (|| {
            let sink = writer.destination.as_mut().unwrap();
            sink.seek(SeekFrom::Start(0))?;
            let mut e = Encoder {
                sink,
                pos: 0,
                base: 0,
            };
            e.prefix(writer.compression_settings)?;
            e.sink.check_io()?;
            Ok::<_, io::Error>(e.pos)
        })();
        match result {
            Ok(end) => {
                debug_assert_eq!(end, encode::PREFIX_END);
                writer.extent = end;
                Ok(writer)
            }
            Err(cause) => {
                let cause = Error::io("writing file bootstrap", 0, 0, cause);
                let destination = writer.destination.take().unwrap();
                let stage = destination.bootstrap_stage(&cause);
                writer.progress = stage;
                let error = writer.failed(cause);
                Err(WriteFailure {
                    destination: destination.into_inner(),
                    error,
                    progress: WriteProgress {
                        stage,
                        accepted_entries: 0,
                        extent: None,
                    },
                })
            }
        }
    }
    fn prepare_target(
        tree: &[u8],
        field: &[u8],
        budget: MemoryBudget,
        config: WriterConfig,
        request: TargetRequest<'_>,
        owner: Option<Reservation>,
    ) -> Result<Self, Error> {
        for name in [tree, field] {
            if name.is_empty() || name.contains(&0) {
                return Err(Error::new(
                    ErrorKind::InvalidRequest,
                    "invalid literal writer name",
                    0,
                    name.len() as u64,
                ));
            }
        }
        if encode::key_bytes(b"TBasket", field, tree, true) + 19 > i16::MAX as usize {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "basket key header exceeds admitted width",
                0,
                0,
            ));
        }
        let (plan, schema, title) = request.prepare(&budget, tree, field, config)?;
        // Raw metadata streams with bounded framing. The compressed path also
        // charges its explicit staging of each measured metadata unit.
        let finish = budget.reserve(256)?;
        // Reserve a conservative per-owner bound for shared read-only
        // built-in declaration tables as well as dynamic schema storage.
        let declarations = budget.reserve(if plan.record().is_some() || owner.is_none() {
            0
        } else {
            plan.profile().resident_bytes()
        })?;
        let mut tree_owned = budget.allocate_buffer(tree.len())?;
        tree_owned.as_mut_slice().copy_from_slice(tree);
        let mut field_owned = budget.allocate_buffer(field.len())?;
        field_owned.as_mut_slice().copy_from_slice(field);
        let pending = budget.allocate_buffer(0)?;
        let index = BudgetArray::filled(&budget, 0, BasketIndex::default(), 0)?;
        let offsets = BudgetArray::filled(&budget, 0, 0u32, 0)?;
        Ok(Self {
            destination: None,
            budget,
            tree: tree_owned,
            field: field_owned,
            title,
            schema,
            pending,
            used: 0,
            pending_rows: 0,
            offsets,
            plan,
            compression: None,
            compression_settings: config.compression.settings(),
            user_info: None,
            info_bytes: None,
            index,
            baskets: 0,
            entries: 0,
            target: config.basket_entries,
            extent: 0,
            coordinated_tail: None,
            progress: WriteStage::Incomplete,
            failure: None,
            _owner: owner,
            _finish: finish,
            _declarations: declarations,
        })
    }
    // Validate fixed leaf-list metadata before bootstrap, even for an empty raw tree.
    // Compressed output also reserves its known initial finish buffers here.
    fn admit_initial_output(&mut self) -> Result<(), Error> {
        if let Some(target) = self.plan.skim() {
            return target.admit_empty(
                &self.budget,
                self.tree.as_slice(),
                self.compression.as_mut(),
            );
        }
        let fixed_tree_size = self
            .plan
            .fixed()
            .map(|_| {
                encode::tree_size(&self.names(), &[], 0).map_err(|_| {
                    Error::codec(
                        ErrorKind::InvalidRequest,
                        "fixed leaf-list metadata exceeds ROOT frame",
                    )
                })
            })
            .transpose()?;
        if self.compression.is_none() {
            return Ok(());
        }
        let info_body = self.streamer_info_bytes()?;
        let names = self.names();
        let measure = |cause| Error::io("measuring initial compressed metadata", 0, 0, cause);
        let standalone = self.plan.standalone();
        let (output_body, metadata) = if standalone.is_some() {
            (0, compressed::metadata_stage(0, 0, info_body))
        } else {
            let tree_key = encode::key_bytes(b"TTree", names.tree, b"", false);
            let tree_body = match fixed_tree_size {
                Some(size) => size,
                None => encode::tree_size(&names, &[], 0).map_err(measure)?,
            };
            (
                tree_body,
                compressed::metadata_stage(tree_key, tree_body, info_body),
            )
        };
        let compression = self.compression.as_mut().expect("compression output");
        let growth = compression.reserve(&self.budget, output_body.max(info_body), metadata, 0)?;
        compression.apply(growth);
        Ok(())
    }
    pub fn state(&self) -> WriterState {
        if self.failure.is_some() {
            WriterState::Failed
        } else {
            WriterState::Open
        }
    }
    pub fn accounting(&self) -> Accounting {
        self.budget.snapshot()
    }
    pub fn finish_workspace_bytes(&self) -> u64 {
        self._finish.bytes()
    }
    pub fn memory_budget(&self) -> MemoryBudget {
        self.budget.clone()
    }
    pub fn entries(&self) -> u64 {
        self.entries
    }
    pub fn schema(&self) -> &crate::Schema {
        &self.schema
    }
    fn preflight_error(&self, error: Error) -> WriteError {
        WriteError {
            error: Rc::new(error),
            schema: Some(self.schema.clone()),
            progress: Some(self.write_progress()),
        }
    }
    fn check_open(&mut self) -> Result<(), WriteError> {
        if let Some(error) = &self.failure {
            Err(error.clone())
        } else {
            self.check_cancelled("continuing writer output")
        }
    }
    fn check_cancelled(&mut self, context: &'static str) -> Result<(), WriteError> {
        self.destination
            .as_ref()
            .expect("writer destination")
            .check(context, self.extent)
            .map_err(|error| self.failed(error))
    }
    fn release_pending(&mut self) {
        self.pending.release();
        self.offsets.release();
        self.index.release();
        self._finish.release();
        self.compression = None;
        self.user_info = None;
    }
    fn names(&self) -> Names<'_> {
        self.names_with_user_info(self.user_info.as_ref())
    }
    fn names_with_user_info<'a>(&'a self, user_info: Option<&'a user_info::Snapshot>) -> Names<'a> {
        Names {
            tree: self.tree.as_slice(),
            field: self.field.as_slice(),
            leaf_title: self.title.as_slice(),
            layout: self.plan.layout(),
            compression: self.compression_settings,
            user_info,
        }
    }
    fn failed(&mut self, mut error: Error) -> WriteError {
        if error.kind == ErrorKind::Cancelled {
            self.release_pending();
        }
        if let Some(context) = error.encode_context_mut() {
            if self.plan.record().is_some_and(|record| !record.standalone) {
                context.entries = Some(self.entries..self.entries + 1);
            }
            context.accounting = self.budget.snapshot();
        }
        let error = WriteError {
            error: Rc::new(error),
            schema: Some(self.schema.clone()),
            progress: Some(WriteProgress {
                stage: self.progress,
                accepted_entries: self.entries,
                extent: matches!(
                    self.progress,
                    WriteStage::Finalized | WriteStage::Flushed | WriteStage::FileSynced
                )
                .then_some(self.extent),
            }),
        };
        self.failure = Some(error.clone());
        error
    }
    fn admit_append(&mut self, rows: usize, row_bytes: usize) -> Result<usize, WriteError> {
        if rows == 0 {
            return Ok(self.target);
        }
        let combined = self.pending_rows.checked_add(rows).ok_or_else(|| {
            self.preflight_error(Error::codec(
                ErrorKind::InvalidRequest,
                "append size overflow",
            ))
        })?;
        let mut target = self.target;
        loop {
            match self.preflight(rows, target, row_bytes) {
                Ok(()) => break,
                Err(error)
                    if target > 1
                        && (error.kind == ErrorKind::ResourceLimit
                            || error.context == BASKET_CAPACITY) =>
                {
                    target = (target.min(combined) / 2).max(1);
                }
                Err(error) => return Err(self.preflight_error(error)),
            }
        }
        if self.pending_rows >= target {
            self.flush_basket()?;
        }
        Ok(target)
    }

    fn preflight(&mut self, appended: usize, target: usize, row_bytes: usize) -> Result<(), Error> {
        let rows = self.pending_rows.checked_add(appended).ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidRequest,
                "append size overflow",
                self.extent,
                0,
            )
        })?;
        // A smaller target may close the pending basket before any new entry
        // is accepted. Admit the existing basket and all new baskets together.
        let flush_pending = self.pending_rows >= target;
        let (pending, used) = if flush_pending {
            (0, 0)
        } else {
            (self.pending_rows, self.used)
        };
        let baskets = (pending + appended)
            .div_ceil(target)
            .checked_add(self.baskets + usize::from(flush_pending))
            .ok_or_else(|| Error::new(ErrorKind::InvalidRequest, "basket count overflow", 0, 0))?;
        let entries = self
            .entries
            .checked_add(appended as u64)
            .ok_or_else(|| Error::new(ErrorKind::InvalidRequest, "entry count overflow", 0, 0))?;
        let header = encode::key_bytes(
            b"TBasket",
            self.field.as_slice(),
            self.tree.as_slice(),
            true,
        ) + 19;
        if entries > i64::MAX as u64 || baskets > 0x3fffffff / 20 - 1 {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "ROOT tree entry or basket count",
                self.extent,
                0,
            ));
        }
        let mut new_index = if baskets > self.index.as_slice().len() {
            Some(BudgetArray::filled(
                &self.budget,
                baskets,
                BasketIndex::default(),
                self.extent,
            )?)
        } else {
            None
        };
        let prospective = new_index
            .as_ref()
            .map_or(self.index.as_slice(), |index| index.as_slice());
        let tree_body = encode::tree_size(&self.names(), &prospective[..baskets], entries)
            .map_err(|cause| Error::io("measuring final tree metadata", self.extent, 0, cause))?;
        let tree_key = encode::key_bytes(b"TTree", self.tree.as_slice(), b"", false);
        let info = self.streamer_info_bytes()?;
        let other_output = self.coordinated_tail.unwrap_or_else(|| {
            (encode::key_bytes(b"TList", b"StreamerInfo", b"Doubly linked list", true)
                + info
                + 2 * encode::key_bytes(b"TFile", encode::FILE_NAME, b"", true)
                + tree_key
                + 8
                + 30) as u64
        });
        let finish = (tree_key + 8 + tree_body) as u64 + other_output;
        let end = self
            .extent
            .checked_add(self.used as u64)
            .and_then(|n| n.checked_add((appended as u64).saturating_mul(row_bytes as u64)))
            .and_then(|n| {
                n.checked_add(if self.plan.has_offsets() {
                    (rows as u64).saturating_mul(12)
                } else {
                    0
                })
            })
            .and_then(|n| {
                n.checked_add(((baskets - self.baskets) as u64).saturating_mul(header as u64))
            })
            .and_then(|n| n.checked_add(finish));
        if end.is_none_or(|n| n > encode::MAX_FILE_EXTENT) {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "ROOT writer file extent",
                self.extent,
                0,
            ));
        }
        let first = appended.min(target - pending);
        let later = (appended - first).min(target);
        let stored_size = |existing: usize, occupied: usize, payload_rows: usize| {
            let payload = payload_rows.checked_mul(row_bytes)?.checked_add(existing)?;
            let offsets = if occupied != 0 && self.plan.has_offsets() {
                occupied.checked_add(2)?.checked_mul(4)?
            } else {
                0
            };
            let logical = payload.checked_add(offsets)?;
            (logical <= i32::MAX as usize - header).then_some((
                if self.compression.is_some() {
                    logical
                } else {
                    payload
                },
                logical,
            ))
        };
        let prior = if flush_pending {
            stored_size(self.used, self.pending_rows, 0)
        } else {
            Some((0, 0))
        };
        let (needed, compression_input) = stored_size(used, pending + first, first)
            .zip(stored_size(0, later, later))
            .zip(prior)
            .map(|((first, later), old)| {
                (
                    first.0.max(later.0).max(old.0),
                    first.1.max(later.1).max(old.1),
                )
            })
            .ok_or_else(|| Error::codec(ErrorKind::InvalidRequest, BASKET_CAPACITY))?;
        let needed_rows = rows.min(target);
        let mut new_offsets =
            if self.plan.has_offsets() && needed_rows > self.offsets.as_slice().len() {
                Some(BudgetArray::filled(
                    &self.budget,
                    needed_rows,
                    0u32,
                    self.extent,
                )?)
            } else {
                None
            };
        let mut new_payload = if needed > self.pending.len() {
            Some(self.budget.allocate_buffer(needed)?)
        } else {
            None
        };
        let compression_growth = self
            .compression
            .as_ref()
            .map(|compression| {
                compression.reserve(
                    &self.budget,
                    compression_input.max(tree_body).max(info),
                    compressed::metadata_stage(tree_key, tree_body, info),
                    self.extent,
                )
            })
            .transpose()?;
        if let Some(index) = &mut new_index {
            index.as_mut_slice()[..self.baskets]
                .copy_from_slice(&self.index.as_slice()[..self.baskets]);
        }
        if let Some(payload) = &mut new_payload {
            payload.as_mut_slice()[..self.used]
                .copy_from_slice(&self.pending.as_slice()[..self.used]);
        }
        if let Some(offsets) = &mut new_offsets {
            offsets.as_mut_slice()[..self.pending_rows]
                .copy_from_slice(&self.offsets.as_slice()[..self.pending_rows]);
        }
        if let Some(index) = new_index {
            self.index = index;
        }
        if let Some(payload) = new_payload {
            self.pending = payload;
        }
        if let Some(offsets) = new_offsets {
            self.offsets = offsets;
        }
        if let Some(growth) = compression_growth {
            self.compression
                .as_mut()
                .expect("compression output")
                .apply(growth);
        }
        Ok(())
    }
    pub fn append(&mut self, values: &[i32]) -> Result<(), WriteError> {
        self.append_scalars(crate::PrimitiveSlice::I32(values))
    }
    /// Append borrowed values with the exact declared target type.
    pub fn append_scalars(&mut self, values: crate::PrimitiveSlice<'_>) -> Result<(), WriteError> {
        self.check_open()?;
        let Plan::Scalar(kind) = self.plan else {
            return Err(self.preflight_error(Error::codec(
                ErrorKind::InvalidRequest,
                "scalar input requires a scalar writer target",
            )));
        };
        if values.kind() != kind {
            return Err(self.preflight_error(Error::codec(
                ErrorKind::InvalidRequest,
                "scalar writer input differs from declared target type",
            )));
        }
        if values.is_empty() {
            return Ok(());
        }
        let target = self.admit_append(values.len(), self.plan.row_capacity())?;
        use crate::PrimitiveSlice::*;
        match values {
            Bool(values) => self.append_native(values, target, |value| [u8::from(value)]),
            I8(values) => self.append_native(values, target, i8::to_be_bytes),
            U8(values) => self.append_native(values, target, u8::to_be_bytes),
            I16(values) => self.append_native(values, target, i16::to_be_bytes),
            U16(values) => self.append_native(values, target, u16::to_be_bytes),
            I32(values) => self.append_native(values, target, i32::to_be_bytes),
            U32(values) => self.append_native(values, target, u32::to_be_bytes),
            I64(values) => self.append_native(values, target, i64::to_be_bytes),
            U64(values) => self.append_native(values, target, u64::to_be_bytes),
            F32(values) => self.append_native(values, target, f32::to_be_bytes),
            F64(values) => self.append_native(values, target, f64::to_be_bytes),
        }
    }
    fn append_native<T: Copy, const WIDTH: usize>(
        &mut self,
        mut values: &[T],
        target: usize,
        encode: impl Fn(T) -> [u8; WIDTH],
    ) -> Result<(), WriteError> {
        while !values.is_empty() {
            let count = (target - self.pending_rows).min(values.len());
            let end = self.used + count * WIDTH;
            let bytes = &mut self.pending.as_mut_slice()[self.used..end];
            let destination = self.destination.as_ref().expect("writer destination");
            if let Some(token) = destination.cancellation() {
                let (words, _) = bytes.as_chunks_mut::<WIDTH>();
                for (i, (word, &value)) in words.iter_mut().zip(values).enumerate() {
                    if token.is_cancelled() {
                        // Cancellation releases the basket, but progress includes
                        // every entry accepted before the cancellation check.
                        self.entries += i as u64;
                        return self.check_cancelled("accepting scalar entry");
                    }
                    *word = encode(value);
                }
            } else {
                crate::primitive::encode_words(&values[..count], bytes, &encode);
            }
            self.used = end;
            self.pending_rows += count;
            self.entries += count as u64;
            values = &values[count..];
            if self.pending_rows == target {
                self.flush_basket()?;
            }
        }
        self.check_cancelled("completing scalar append")
    }
    pub fn encoder(&self) -> Option<&crate::PreparedEncoder> {
        self.plan.record().map(|record| &record.encoder)
    }
    /// Bind already validated shared record columns; input borrows end on return.
    pub fn append_records(&mut self, input: crate::RecordColumns<'_>) -> Result<(), WriteError> {
        self.check_open()?;
        let Some(record) = self.plan.record() else {
            return Err(self.preflight_error(Error::codec(
                ErrorKind::InvalidRequest,
                "scalar writer requires scalar input",
            )));
        };
        if record.standalone
            || !(input.compatible(record.encoder.schema())
                || record.encoder.is_vector() && input.compatible_vector(record.encoder.schema())
                || record.encoder.string_encoding().is_some()
                    && input.compatible_bytes(record.encoder.schema()))
        {
            return Err(self.preflight_error(Error::codec(
                ErrorKind::InvalidRequest,
                "record writer input schema or mode mismatch",
            )));
        }
        let encoder = record.encoder.clone();
        let mut row_bytes = 0;
        let bound = self.plan.row_capacity();
        for row in 0..input.len() {
            let value = input.row(row).expect("validated record row");
            self.check_record_row(&encoder, value, row)?;
            row_bytes = row_bytes.max(encoder.record_string_size(value).unwrap_or(bound));
        }
        let target = self.admit_append(input.len(), row_bytes)?;
        for row in 0..input.len() {
            self.write_record_row(
                &encoder,
                input.row(row).expect("validated record row"),
                target,
            )?;
        }
        self.check_cancelled("completing record append")
    }

    fn check_record_row(
        &mut self,
        encoder: &crate::PreparedEncoder,
        input: crate::RecordView<'_>,
        row: usize,
    ) -> Result<(), WriteError> {
        self.check_cancelled("checking record input")?;
        encoder.preflight(input).map_err(|mut error| {
            if let Some(context) = error.encode_context_mut() {
                let entry = self.entries.saturating_add(row as u64);
                context.entries = Some(entry..entry.saturating_add(1));
            }
            self.preflight_error(error)
        })
    }

    fn write_record_row(
        &mut self,
        encoder: &crate::PreparedEncoder,
        input: crate::RecordView<'_>,
        target: usize,
    ) -> Result<(), WriteError> {
        self.check_cancelled("encoding record entry")?;
        self.offsets.as_mut_slice()[self.pending_rows] = self.used as u32;
        let result = encoder.run_branch(input, &mut self.pending.as_mut_slice()[self.used..]);
        let bytes = result.map_err(|error| self.failed(error))?;
        self.check_cancelled("accepting encoded record entry")?;
        self.used += bytes;
        self.pending_rows += 1;
        self.entries += 1;
        if self.pending_rows == target {
            self.flush_basket()?;
        }
        Ok(())
    }
    /// Accept exactly one declared standalone value. Empty object output and
    /// implicit replacement of an accepted value are rejected.
    pub fn write_object(&mut self, input: crate::RecordView<'_>) -> Result<(), WriteError> {
        self.check_open()?;
        let Some(record) = self.plan.record() else {
            return Err(self.preflight_error(Error::codec(
                ErrorKind::InvalidRequest,
                "writer has no object target",
            )));
        };
        if !record.standalone || self.entries != 0 || !input.compatible(record.encoder.schema()) {
            return Err(self.preflight_error(Error::codec(
                ErrorKind::InvalidRequest,
                "standalone object input schema or state mismatch",
            )));
        }
        let encoder = record.encoder.clone();
        encoder
            .preflight(input)
            .map_err(|error| self.preflight_error(error))?;
        self.check_cancelled("encoding standalone object")?;
        let capacity = encoder
            .record_string_size(input)
            .unwrap_or_else(|| encoder.encoded_capacity());
        let pending = self
            .budget
            .allocate_buffer(capacity)
            .map_err(|error| self.preflight_error(error))?;
        let compression_growth = self
            .compression
            .as_ref()
            .map(|compression| compression.reserve(&self.budget, capacity, 0, self.extent))
            .transpose()
            .map_err(|error| self.preflight_error(error))?;
        if let Some(growth) = compression_growth {
            self.compression
                .as_mut()
                .expect("admitted compression output")
                .apply(growth);
        }
        self.pending = pending;
        let result = encoder.run(input, self.pending.as_mut_slice());
        let used = result.map_err(|error| self.failed(error))?;
        self.check_cancelled("accepting standalone object")?;
        self.used = used;
        self.pending_rows = 1;
        self.entries = 1;
        Ok(())
    }
    fn flush_basket(&mut self) -> Result<(), WriteError> {
        if self.plan.standalone().is_some() {
            return Ok(());
        }
        if self.pending_rows == 0 {
            return Ok(());
        }
        self.check_cancelled("starting output basket")?;
        let start = self.extent;
        let names = Names {
            tree: self.tree.as_slice(),
            field: self.field.as_slice(),
            leaf_title: self.title.as_slice(),
            layout: self.plan.layout(),
            compression: self.compression_settings,
            user_info: None,
        };
        let offsets = self
            .plan
            .has_offsets()
            .then(|| &self.offsets.as_slice()[..self.pending_rows]);
        let result = {
            let sink = self.destination.as_mut().unwrap();
            let mut e = Encoder {
                sink,
                pos: start,
                base: start,
            };
            compressed::write_basket(
                &mut e,
                &names,
                compressed::BasketData {
                    payload: self.pending.as_mut_slice(),
                    used: self.used,
                    rows: self.pending_rows,
                    offsets,
                },
                self.compression.as_mut(),
            )
        };
        match result {
            Ok(mut index) => {
                index.first = self.entries - self.pending_rows as u64;
                self.extent += index.bytes as u64;
                self.index.as_mut_slice()[self.baskets] = index;
                self.baskets += 1;
                self.used = 0;
                self.pending_rows = 0;
                self.check_cancelled("completing output basket")
            }
            Err(error) => Err(self.failed(error)),
        }
    }
    fn release_payload(&mut self) {
        self.pending.release();
        self.offsets.release();
        self.used = 0;
    }

    fn flush_and_release_basket(&mut self) -> Result<(), WriteError> {
        if self.plan.skim().is_some() {
            return self.flush_skim(true);
        }
        self.flush_basket()?;
        if self.plan.standalone().is_none() {
            self.release_payload();
        }
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), WriteError> {
        self.check_open()?;
        self.flush_and_release_basket()?;
        if let Err(cause) = self.destination.as_mut().unwrap().flush() {
            return Err(self.failed(Error::io(
                "flushing incomplete destination",
                self.extent,
                0,
                cause,
            )));
        }
        self.check_cancelled("completing destination flush")
    }
    // Appending entries changes the basket index, but the class declarations
    // stay fixed until a UserInfo update is accepted.
    fn streamer_info_bytes(&mut self) -> Result<usize, Error> {
        if let Some(bytes) = self.info_bytes {
            return Ok(bytes);
        }
        let bytes = self
            .plan
            .profile()
            .size(self.extra_declarations())
            .map_err(|cause| Error::io("measuring class metadata", self.extent, 0, cause))?;
        self.info_bytes = Some(bytes);
        Ok(bytes)
    }
    fn extra_declarations(&self) -> &[Option<&'static metadata::Class>] {
        self.extra_declarations_for(self.user_info.as_ref())
    }
    fn extra_declarations_for<'a>(
        &'a self,
        snapshot: Option<&'a user_info::Snapshot>,
    ) -> &'a [Option<&'static metadata::Class>] {
        let base = self.base_extra_declarations();
        snapshot.map_or(base, |snapshot| snapshot.declarations_or(base))
    }
    fn base_extra_declarations(&self) -> &[Option<&'static metadata::Class>] {
        match &self.plan {
            Plan::Record(record) => record.declarations.as_slice(),
            Plan::Skim(skim) => skim
                .declarations
                .as_ref()
                .map_or(&[], |decl| decl.classes.as_slice()),
            _ => &[],
        }
    }
    fn key_class(&self) -> &[u8] {
        match &self.plan {
            Plan::Record(record) if record.standalone => record.encoder.target().name(),
            Plan::Skim(skim) => skim.class.name(),
            _ => b"TTree",
        }
    }

    fn remaining_output(&self) -> Result<u64, Error> {
        if let Some(target) = self.plan.skim() {
            return Ok(target
                .output_extent(self.tree.as_slice(), self.user_info.as_ref())?
                .extent);
        }
        let names = self.names();
        let header = encode::key_bytes(self.key_class(), names.tree, b"", true);
        if let Some(record) = self.plan.standalone() {
            let body = if self.entries == 0 {
                record.encoder.encoded_capacity()
            } else {
                self.used
            };
            return Ok((header + body) as u64);
        }
        let pending = usize::from(self.pending_rows != 0);
        let index = &self.index.as_slice()[..self.baskets + pending];
        let tree = encode::tree_size(&names, index, self.entries)
            .map_err(|cause| Error::io("measuring pending tree output", self.extent, 0, cause))?;
        self.remaining_output_for(&names, tree, header)
    }

    fn remaining_output_for(
        &self,
        names: &Names<'_>,
        tree: usize,
        header: usize,
    ) -> Result<u64, Error> {
        let basket = if self.pending_rows == 0 {
            0
        } else {
            let offsets = if self.plan.has_offsets() {
                (self.pending_rows + 2) * 4
            } else {
                0
            };
            encode::basket_key_bytes(names) + self.used + offsets
        };
        Ok((header + tree + basket) as u64)
    }

    fn final_key(&self) -> Result<KeyRecord<'_>, Error> {
        if let Some(target) = self.plan.skim() {
            return target.final_key(
                self.tree.as_slice(),
                self.entries,
                self.compression_settings,
                self.user_info.as_ref(),
            );
        }
        let names = self.names();
        let index = &self.index.as_slice()[..self.baskets];
        let class = self.key_class();
        let standalone = self.plan.standalone().is_some();
        let (decoded, body) = if standalone {
            (
                self.used,
                KeyBody::Object(&self.pending.as_slice()[..self.used]),
            )
        } else {
            let bytes = encode::tree_size(&names, index, self.entries).map_err(|cause| {
                Error::io("measuring final tree metadata", self.extent, 0, cause)
            })?;
            (
                bytes,
                KeyBody::Tree {
                    names,
                    index,
                    entries: self.entries,
                },
            )
        };
        Ok(KeyRecord {
            class,
            name: names.tree,
            title: b"",
            decoded,
            body,
        })
    }
    fn finish_inner(&mut self) -> Result<(), WriteError> {
        self.check_open()?;
        let standalone = self.plan.standalone().is_some();
        if standalone && self.entries != 1 {
            return Err(self.preflight_error(Error::codec(
                ErrorKind::InvalidRequest,
                "standalone output requires one accepted object",
            )));
        }
        self.flush_and_release_basket()?;
        let tree_offset = self.extent;
        let mut destination = self.destination.take().expect("writer destination");
        let mut compression = self.compression.take();
        let result = (|| {
            let info_body = self.streamer_info_bytes()?;
            let key = self.final_key()?;
            let profile = self.plan.profile();
            let extra = self.extra_declarations();
            let catalogue = KeyRecord {
                class: b"TList",
                name: b"StreamerInfo",
                title: b"Doubly linked list",
                decoded: info_body,
                body: KeyBody::StreamerInfo { profile, extra },
            };
            compressed::finalize(
                &mut destination,
                tree_offset,
                &key,
                &catalogue,
                compression.as_mut(),
                self.compression_settings,
            )
        })();
        self.destination = Some(destination);
        self.compression = compression;
        match result {
            Ok(end) => {
                self.extent = end;
                self.progress = WriteStage::Finalized;
            }
            Err(error) => return Err(self.failed(error)),
        }
        if let Err(cause) = self.destination.as_mut().unwrap().flush() {
            return Err(self.failed(Error::io(
                "flushing finalized destination",
                self.extent,
                0,
                cause,
            )));
        }
        self.progress = WriteStage::Flushed;
        self.check_cancelled("completing finalized destination")
    }
    pub fn finish(mut self) -> Result<Finished<W>, WriteFailure<W>> {
        let result = self.finish_inner();
        let progress = self.write_progress();
        let destination = self.destination.take().unwrap().into_inner();
        match result {
            Ok(()) => Ok(Finished {
                destination,
                entries: self.entries,
                extent: self.extent,
                progress,
                schema: self.schema.clone(),
                file_version: encode::file_version(self.extent),
            }),
            Err(error) => Err(WriteFailure {
                destination,
                error,
                progress,
            }),
        }
    }
    fn write_progress(&self) -> WriteProgress {
        WriteProgress {
            stage: self.progress,
            accepted_entries: self.entries,
            extent: if self.failure.is_some() && self.progress == WriteStage::Incomplete {
                None
            } else {
                Some(self.extent)
            },
        }
    }
    pub fn abort(mut self) -> Result<Aborted<W>, WriteFailure<W>> {
        let _ = self.check_open();
        let progress = self.write_progress();
        let destination = self.destination.take().unwrap().into_inner();
        match self.failure.take() {
            Some(error) => Err(WriteFailure {
                destination,
                error,
                progress,
            }),
            None => Ok(Aborted {
                destination,
                progress,
            }),
        }
    }
}

fn check_empty<W: Write + Seek>(destination: &mut W) -> Result<(), Error> {
    let original = destination
        .stream_position()
        .map_err(|e| Error::io("initial destination cursor", 0, 0, e))?;
    let len = destination
        .seek(SeekFrom::End(0))
        .map_err(|e| Error::io("initial destination length", 0, 0, e))?;
    destination
        .seek(SeekFrom::Start(original))
        .map_err(|e| Error::io("restoring destination cursor", original, 0, e))?;
    if len != 0 {
        return Err(Error::new(
            ErrorKind::InvalidRequest,
            "writer requires an initially empty destination",
            0,
            len,
        ));
    }
    Ok(())
}
