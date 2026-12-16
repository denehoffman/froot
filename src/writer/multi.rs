mod copy;
pub use copy::KeyCopyOptions;
mod ntuples;
pub use ntuples::RNTupleHandle;

use super::user_info::SnapshotInput;
use super::{
    Aborted, CompressedOutput, Durability, FileWriter, FixedLeaf, KeyBody, KeyRecord,
    RecordRequest, TargetRequest, TreeBranchTarget, TreeBranchValues, UserInfoBuilder, WriteError,
    WriteFailure, WriteOptions, WriteProgress, WriteStage, WriterConfig, WriterInput,
    WriterInputMapping, WriterState, check_empty,
    encode::{self, DirectoryHeader, Encoder, KeyLocation, PayloadSize},
    metadata, open_compression,
    output::Output,
    rntuple::{self, RNTupleWriter},
};
use crate::UserInfo;
use crate::{
    Accounting, BudgetBuffer, EncodeTarget, EncoderRegistry, Error, ErrorKind, LeafValues,
    MemoryBudget, PreparedEncoder, PrimitiveSlice, PrimitiveType, RecordColumns, RecordView,
    Reservation, Schema, resources::BudgetArray,
};
use std::{
    io::{self, Seek, Write},
    rc::Rc,
};

/// How to allocate an object's key cycle within its directory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyCycle {
    #[default]
    RejectDuplicate,
    Next,
    Exact(i16),
}

#[derive(Clone)]
struct Handle {
    owner: Rc<Reservation>,
    index: usize,
}

/// A directory in one open file writer.
#[derive(Clone)]
pub struct DirectoryHandle(Handle);
/// A fixed-schema tree in one open file writer.
#[derive(Clone)]
pub struct DatasetHandle(Handle);
/// A declared standalone object in one open file writer.
#[derive(Clone)]
pub struct ObjectHandle(Handle);

/// The fixed representation of a tree's branch.
pub enum TreeWriteTarget<'a> {
    Scalar(PrimitiveType),
    LeafList(&'a [FixedLeaf<'a>]),
    CString {
        maximum: usize,
    },
    Record {
        target: EncodeTarget<'a>,
        registry: &'a EncoderRegistry,
    },
}

/// Receipt for a finalized multi-object file in a supplied destination.
pub struct MultiFinished<W> {
    pub destination: W,
    pub extent: u64,
    pub progress: WriteProgress,
    pub file_version: u32,
    entries: BudgetArray<Option<u64>>,
    rntuple_entries: BudgetArray<Option<u64>>,
    owner: Rc<Reservation>,
}

impl<W> MultiFinished<W> {
    pub fn entries(&self, dataset: &DatasetHandle) -> Result<u64, Error> {
        let index = check_handle(&self.owner, &dataset.0)?;
        Ok(self.entries.as_slice()[index].expect("finalized dataset handle"))
    }

    pub(super) fn without_destination(self) -> MultiFinished<()> {
        MultiFinished {
            destination: (),
            extent: self.extent,
            progress: self.progress,
            file_version: self.file_version,
            entries: self.entries,
            rntuple_entries: self.rntuple_entries,
            owner: self.owner,
        }
    }
}

struct Key {
    name: BudgetBuffer,
    title: BudgetBuffer,
    directory: usize,
    cycle: i16,
    kept: bool,
    seek: u64,
    payload: PayloadSize,
    target: KeyTarget,
}

enum KeyTarget {
    Directory,
    Pending(usize),
    RNTuple(usize),
    Written {
        class: &'static metadata::Class,
        declarations: BudgetArray<Option<&'static metadata::Class>>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OutputTarget {
    Classic(usize),
    RNTuple(usize),
}

struct PendingKey {
    key: Key,
    storage: Option<KeyStorage>,
}

struct KeyStorage {
    keys: BudgetArray<Option<Key>>,
    order: BudgetArray<usize>,
}

pub(super) struct Declarations {
    pub(super) classes: BudgetArray<Option<&'static metadata::Class>>,
    record_bytes: u64,
    _scope: Reservation,
}

impl Key {
    fn class<'a, W: Write + Seek>(&self, targets: &'a [Option<FileWriter<W>>]) -> &'a [u8] {
        match self.target {
            KeyTarget::Pending(index) => targets[index]
                .as_ref()
                .expect("declared target")
                .key_class(),
            KeyTarget::Directory => b"TDirectory",
            KeyTarget::RNTuple(_) => rntuple::CLASS,
            KeyTarget::Written { class, .. } => class.name,
        }
    }

    fn wire_cycle(&self) -> i16 {
        if self.kept { -self.cycle } else { self.cycle }
    }
}

/// Incrementally write trees and standalone objects into one new ROOT file.
/// The destination and budget belong to the file, and all handles are checked
/// against that owner. Drop performs no finalization.
pub struct MultiFileWriter<W> {
    destination: Option<Output<W>>,
    sync_file: Option<fn(&mut W) -> io::Result<()>>,
    budget: MemoryBudget,
    owner: Rc<Reservation>,
    config: WriterConfig,
    compression: Option<CompressedOutput>,
    keys: BudgetArray<Option<Key>>,
    order: Option<BudgetArray<usize>>,
    key_count: usize,
    targets: BudgetArray<Option<FileWriter<W>>>,
    receipt: Option<BudgetArray<Option<u64>>>,
    target_count: usize,
    ntuples: BudgetArray<Option<RNTupleWriter<W>>>,
    ntuple_receipt: Option<BudgetArray<Option<u64>>>,
    ntuple_count: usize,
    declarations: Declarations,
    index_bytes: u64,
    extent: u64,
    entries: u64,
    stage: WriteStage,
    failure: Option<WriteError>,
    _control: Reservation,
}

impl<W: Write + Seek> MultiFileWriter<W> {
    pub fn new(destination: W, options: WriteOptions) -> Result<Self, WriteFailure<W>> {
        Self::open(destination, options, None, None)
    }

    /// Supply a file synchronization operation for `Durability::FileSync`.
    ///
    /// The operation must synchronize the destination's contents and metadata
    /// without changing its contents or position. It is checked on the empty
    /// destination before writing and called again after finalization and flush.
    pub fn new_with_sync(
        destination: W,
        options: WriteOptions,
        sync_file: fn(&mut W) -> io::Result<()>,
    ) -> Result<Self, WriteFailure<W>> {
        Self::open(destination, options, None, Some(sync_file))
    }

    pub(super) fn open(
        destination: W,
        mut options: WriteOptions,
        budget: Option<MemoryBudget>,
        sync_file: Option<fn(&mut W) -> io::Result<()>>,
    ) -> Result<Self, WriteFailure<W>> {
        let mut destination = Output::new(destination, options.cancellation.take());
        let sync_file = sync_file.filter(|_| options.durability == Durability::FileSync);
        let config = WriterConfig {
            basket_entries: options.basket_entries,
            compression: options.compression,
        };
        let initialize = || {
            options.check_supplied_durability(sync_file.is_some())?;
            check_empty(&mut destination)?;
            if let Some(sync_file) = sync_file {
                destination.sync(
                    sync_file,
                    "checking supplied destination synchronization support",
                    0,
                )?;
            }
            destination.check("opening coordinated destination", 0)?;
            let budget = match budget {
                Some(budget) => budget,
                None => crate::capacity::resolve(options.memory)?,
            };
            let control = budget
                .reserve((std::mem::size_of::<Self>() - std::mem::size_of::<Option<W>>()) as u64)?;
            let owner = Rc::new(budget.reserve(
                (std::mem::size_of::<Reservation>() + 2 * std::mem::size_of::<usize>()) as u64,
            )?);
            let compression =
                open_compression(&budget, config.compression, options.parallel_compression)?;
            let keys = BudgetArray::empty_slots(&budget, 0)?;
            let order = BudgetArray::filled(&budget, 0, 0usize, 0)?;
            let targets = BudgetArray::empty_slots(&budget, 0)?;
            let receipt = BudgetArray::empty_slots(&budget, 0)?;
            let ntuples = BudgetArray::empty_slots(&budget, 0)?;
            let ntuple_receipt = BudgetArray::empty_slots(&budget, 0)?;
            let classes = declarations(&budget, &[], metadata::Profile::Fixed(0).classes())?
                .expect("built-in declarations");
            Ok::<_, Error>((
                budget,
                control,
                owner,
                compression,
                keys,
                order,
                targets,
                receipt,
                ntuples,
                ntuple_receipt,
                classes,
            ))
        };
        let (
            budget,
            control,
            owner,
            compression,
            keys,
            order,
            targets,
            receipt,
            ntuples,
            ntuple_receipt,
            classes,
        ) = match initialize() {
            Ok(state) => state,
            Err(error) => {
                return Err(WriteFailure {
                    destination: destination.into_inner(),
                    error: error.into(),
                    progress: progress(WriteStage::Untouched, 0, None),
                });
            }
        };
        let mut output = Encoder {
            sink: &mut destination,
            pos: 0,
            base: 0,
        };
        if let Err(cause) = output
            .seek(0)
            .and_then(|()| output.prefix(config.compression.settings()))
            .and_then(|()| output.sink.check_io())
        {
            let error = Error::io("writing file bootstrap", 0, 0, cause);
            let stage = destination.bootstrap_stage(&error);
            return Err(WriteFailure {
                destination: destination.into_inner(),
                error: error.into(),
                progress: progress(stage, 0, None),
            });
        }
        Ok(Self {
            destination: Some(destination),
            sync_file,
            budget,
            owner,
            config,
            compression,
            keys,
            order: Some(order),
            key_count: 0,
            targets,
            receipt: Some(receipt),
            target_count: 0,
            ntuples,
            ntuple_receipt: Some(ntuple_receipt),
            ntuple_count: 0,
            declarations: classes,
            index_bytes: (2 * encode::key_bytes(b"TFile", encode::FILE_NAME, b"", true) + 30)
                as u64,
            extent: encode::PREFIX_END,
            entries: 0,
            stage: WriteStage::Incomplete,
            failure: None,
            _control: control,
        })
    }

    pub fn root(&self) -> DirectoryHandle {
        DirectoryHandle(self.handle(0))
    }

    pub fn accounting(&self) -> Accounting {
        self.budget.snapshot()
    }

    pub fn memory_budget(&self) -> MemoryBudget {
        self.budget.clone()
    }

    pub fn state(&self) -> WriterState {
        if self.failure.is_some() {
            WriterState::Failed
        } else {
            WriterState::Open
        }
    }

    pub fn add_directory(
        &mut self,
        parent: &DirectoryHandle,
        name: &[u8],
    ) -> Result<DirectoryHandle, WriteError> {
        self.add_directory_inner(parent, name)
            .map_err(|error| self.with_progress(error))
    }

    pub(super) fn find_directory(
        &mut self,
        parent: &DirectoryHandle,
        name: &[u8],
    ) -> Result<DirectoryHandle, WriteError> {
        self.check_open()?;
        let parent = check_handle(&self.owner, &parent.0)
            .map_err(|error| self.with_progress(error.into()))?;
        let (position, key) = self.keys.as_slice()[..self.key_count]
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| slot.as_ref().map(|key| (index, key)))
            .filter(|(_, key)| key.directory == parent && key.name.as_slice() == name)
            .max_by_key(|(_, key)| key.cycle)
            .ok_or_else(|| {
                self.with_progress(
                    Error::codec(ErrorKind::InvalidRequest, "output directory not found").into(),
                )
            })?;
        if !matches!(key.target, KeyTarget::Directory) {
            return Err(self.with_progress(
                Error::new(
                    ErrorKind::Unsupported,
                    "output key is not a directory",
                    key.seek,
                    0,
                )
                .into(),
            ));
        }
        Ok(DirectoryHandle(self.handle(position + 1)))
    }

    fn add_directory_inner(
        &mut self,
        parent: &DirectoryHandle,
        name: &[u8],
    ) -> Result<DirectoryHandle, WriteError> {
        self.check_open()?;
        let directory = check_handle(&self.owner, &parent.0)?;
        let mut pending = self.prepare_key(
            directory,
            name,
            b"",
            b"TDirectory",
            KeyCycle::RejectDuplicate,
        )?;
        let start = self.extent;
        let location = self.location(&pending.key, start);
        let header = encode::key_bytes(b"TDirectory", name, b"", location.wide());
        let index_growth = (header + encode::key_bytes(b"TDirectory", name, b"", true) + 12) as u64;
        let output_growth = index_growth + (header + 60) as u64;
        check_extent(
            start,
            self.remaining_output(None, &self.declarations)? + output_growth,
        )?;
        let mut output = Encoder {
            sink: self.destination.as_mut().expect("writer destination"),
            pos: start,
            base: start,
        };
        let write = output
            .located_key(b"TDirectory", name, b"", location, PayloadSize::raw(60))
            .and_then(|()| {
                output.directory_header(DirectoryHeader {
                    location,
                    name_bytes: header as u32,
                    list: 0,
                    list_bytes: 0,
                })
            });
        if let Err(cause) = write {
            return Err(self.fail(
                Error::io("writing ROOT directory", start, (header + 60) as u64, cause).into(),
            ));
        }
        self.extent = output.pos;
        pending.key.seek = start;
        pending.key.payload = PayloadSize::raw(60);
        self.index_bytes += index_growth;
        let position = self.insert_key(pending);
        self.check_cancelled("completing output directory")?;
        Ok(DirectoryHandle(self.handle(position + 1)))
    }

    pub fn add_scalar_tree(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        branch: &[u8],
        scalar: PrimitiveType,
    ) -> Result<DatasetHandle, WriteError> {
        self.add_tree(directory, name, branch, TreeWriteTarget::Scalar(scalar))
    }

    /// Declare a tree with an independent scalar branch for each named column.
    ///
    /// Call [`Self::append_scalar_columns`] with slices in declaration order.
    pub fn add_scalar_columns_tree(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        branches: &[(impl AsRef<[u8]>, PrimitiveType)],
    ) -> Result<DatasetHandle, WriteError> {
        self.check_open()?;
        let schema = Schema::build(
            &self.budget,
            name,
            &[],
            branches.iter().map(|(name, kind)| {
                (
                    name.as_ref(),
                    Some(crate::Shape::Primitive(*kind)),
                    std::iter::empty(),
                )
            }),
        )
        .map_err(|error| self.with_progress(error.into()))?;
        self.add_schema_tree(directory, name, &schema)
    }

    /// Declare independent scalar, counted, and object branches in declaration order.
    pub fn add_tree_from_branches(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        branches: &[(impl AsRef<[u8]>, TreeBranchTarget<'_>)],
    ) -> Result<DatasetHandle, WriteError> {
        self.check_open()?;
        let mut schema = Schema::build_graph(
            &self.budget,
            name,
            &[],
            branches.iter().map(|(name, target)| {
                let (shape, dimensions, primitive) = match *target {
                    TreeBranchTarget::Scalar(kind) => {
                        (crate::Shape::Primitive(kind), &[][..], None)
                    }
                    TreeBranchTarget::Object(_) => (crate::Shape::Record, &[][..], None),
                    TreeBranchTarget::Counted {
                        primitive,
                        inner_dimensions,
                        ..
                    } => (crate::Shape::Sequence, inner_dimensions, Some(primitive)),
                };
                (
                    name.as_ref(),
                    Some(shape),
                    std::iter::empty(),
                    None,
                    dimensions.iter().copied(),
                    primitive,
                )
            }),
            std::iter::once((0, branches.len())),
        )
        .map_err(|error| self.with_progress(error.into()))?;
        schema
            .set_tree_bindings(
                &self.budget,
                branches.iter().map(|(_, branch)| match *branch {
                    TreeBranchTarget::Scalar(_) => (None, None),
                    TreeBranchTarget::Object(object) => (None, Some(object.class())),
                    TreeBranchTarget::Counted { counter, .. } => (Some(counter), None),
                }),
            )
            .map_err(|error| self.with_progress(error.into()))?;
        self.add_schema_tree(directory, name, &schema)
    }

    pub(super) fn add_schema_tree(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        schema: &Schema,
    ) -> Result<DatasetHandle, WriteError> {
        self.add_schema_tree_with_registry(
            directory,
            name,
            schema,
            &crate::EncoderRegistry::standard(),
        )
    }

    /// Prepare a schema-based tree with explicit object encoders.
    /// Each object branch needs exactly one registered target version for its class.
    pub fn add_schema_tree_with_registry(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        schema: &Schema,
        registry: &crate::EncoderRegistry,
    ) -> Result<DatasetHandle, WriteError> {
        let first = schema.field_at(0).ok_or_else(|| {
            self.with_progress(
                Error::codec(
                    ErrorKind::Unsupported,
                    "tree schema has no writable branches",
                )
                .into(),
            )
        })?;
        self.add_target(
            directory,
            name,
            first.name(),
            TargetRequest::Skim(schema, registry),
            KeyCycle::default(),
        )
        .map(DatasetHandle)
        .map_err(|error| self.with_progress(error))
    }

    pub(super) fn append_tree_row(
        &mut self,
        dataset: &DatasetHandle,
        row: &crate::ScanRow,
    ) -> Result<(), WriteError> {
        self.access(&dataset.0, true, |target| target.append_skim_row(row))
    }

    pub fn add_tree(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        branch: &[u8],
        target: TreeWriteTarget<'_>,
    ) -> Result<DatasetHandle, WriteError> {
        self.add_tree_with_cycle(directory, name, branch, target, KeyCycle::default())
    }

    pub fn add_tree_with_cycle(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        branch: &[u8],
        target: TreeWriteTarget<'_>,
        cycle: KeyCycle,
    ) -> Result<DatasetHandle, WriteError> {
        let request = match target {
            TreeWriteTarget::Scalar(kind) => TargetRequest::Scalar(kind),
            TreeWriteTarget::LeafList(leaves) => TargetRequest::Fixed(leaves),
            TreeWriteTarget::CString { maximum } => TargetRequest::CString(maximum),
            TreeWriteTarget::Record { target, registry } => TargetRequest::Record(RecordRequest {
                target,
                registry,
                standalone: false,
            }),
        };
        self.add_target(directory, name, branch, request, cycle)
            .map(DatasetHandle)
            .map_err(|error| self.with_progress(error))
    }

    pub fn add_object(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        target: EncodeTarget<'_>,
        registry: &EncoderRegistry,
    ) -> Result<ObjectHandle, WriteError> {
        self.add_object_with_cycle(directory, name, target, registry, KeyCycle::default())
    }

    pub fn add_object_with_cycle(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        target: EncodeTarget<'_>,
        registry: &EncoderRegistry,
        cycle: KeyCycle,
    ) -> Result<ObjectHandle, WriteError> {
        let request = TargetRequest::Record(RecordRequest {
            target,
            registry,
            standalone: true,
        });
        self.add_target(directory, name, name, request, cycle)
            .map(ObjectHandle)
            .map_err(|error| self.with_progress(error))
    }

    pub fn schema(&self, dataset: &DatasetHandle) -> Result<&Schema, WriteError> {
        Ok(self.target(&dataset.0)?.schema())
    }

    pub fn object_encoder(&self, object: &ObjectHandle) -> Result<&PreparedEncoder, WriteError> {
        Ok(self.target(&object.0)?.encoder().expect("object handle"))
    }

    pub fn tree_encoder(
        &self,
        dataset: &DatasetHandle,
    ) -> Result<Option<&PreparedEncoder>, WriteError> {
        Ok(self.target(&dataset.0)?.encoder())
    }

    pub fn entries(&self, dataset: &DatasetHandle) -> Result<u64, WriteError> {
        Ok(self.target(&dataset.0)?.entries())
    }

    pub fn append_scalars(
        &mut self,
        dataset: &DatasetHandle,
        values: PrimitiveSlice<'_>,
    ) -> Result<(), WriteError> {
        self.access(&dataset.0, true, |target| target.append_scalars(values))
    }

    /// Append aligned scalar columns, in the tree's declaration order.
    ///
    /// Every slice must have the declared type and the same length. The
    /// writer checks the entire batch before accepting any entries.
    pub fn append_scalar_columns(
        &mut self,
        dataset: &DatasetHandle,
        columns: &[PrimitiveSlice<'_>],
    ) -> Result<(), WriteError> {
        self.access(&dataset.0, true, |target| {
            target.append_branch_columns(columns.len(), |index| columns[index].into())
        })
    }

    /// Append borrowed scalar, counted, and object columns in declaration order.
    ///
    /// Offsets, stored counters, lengths and primitive types are checked
    /// for the whole batch before any rows are accepted.
    pub fn append_branch_columns(
        &mut self,
        dataset: &DatasetHandle,
        columns: &[TreeBranchValues<'_>],
    ) -> Result<(), WriteError> {
        self.access(&dataset.0, true, |target| {
            target.append_branch_columns(columns.len(), |index| columns[index])
        })
    }

    /// Set or replace a tree's UserInfo, or clear it with `None`.
    pub fn set_user_info(
        &mut self,
        dataset: &DatasetHandle,
        input: Option<&UserInfoBuilder<'_>>,
    ) -> Result<(), WriteError> {
        self.set_user_info_with_registry(dataset, input, &EncoderRegistry::standard())
    }

    /// Attach UserInfo containing records bound through the supplied encoder registry.
    pub fn set_user_info_with_registry(
        &mut self,
        dataset: &DatasetHandle,
        input: Option<&UserInfoBuilder<'_>>,
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.update_user_info(dataset, input.map(SnapshotInput::Build), registry)
    }

    /// Re-encode the source list with fresh ROOT references. `None` clears the list.
    pub fn copy_user_info(
        &mut self,
        dataset: &DatasetHandle,
        source: Option<&UserInfo>,
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.update_user_info(
            dataset,
            source.map(|source| SnapshotInput::Copy {
                source,
                positions: None,
            }),
            registry,
        )
    }

    /// Copy only the given source link positions, in the supplied order.
    pub fn copy_user_info_selected(
        &mut self,
        dataset: &DatasetHandle,
        source: &UserInfo,
        positions: &[usize],
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.update_user_info(
            dataset,
            Some(SnapshotInput::Copy {
                source,
                positions: Some(positions),
            }),
            registry,
        )
    }

    fn update_user_info(
        &mut self,
        dataset: &DatasetHandle,
        input: Option<SnapshotInput<'_>>,
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.check_open()?;
        let index = check_handle(&self.owner, &dataset.0)
            .map_err(|error| self.with_progress(error.into()))?;
        let target = self.target(&dataset.0)?;
        let prepared = (|| {
            let snapshot = target.prepare_user_info(input, registry)?;
            let extra = target.extra_declarations_for(snapshot.as_ref());
            let catalogue = if extra == target.extra_declarations() {
                None
            } else {
                let classes = self.targets.as_slice()[..self.target_count]
                    .iter()
                    .flatten()
                    .enumerate()
                    .flat_map(|(position, target)| {
                        let extra = if position == index {
                            extra
                        } else {
                            target.extra_declarations()
                        };
                        target
                            .plan
                            .profile()
                            .classes()
                            .chain(extra.iter().flatten().copied())
                    });
                declarations(
                    &self.budget,
                    &[],
                    metadata::Profile::Fixed(0)
                        .classes()
                        .chain(classes)
                        .chain(
                            self.ntuples
                                .as_slice()
                                .iter()
                                .flatten()
                                .flat_map(RNTupleWriter::declarations),
                        )
                        .chain(self.written_classes()),
                )?
            };
            let tail = self.remaining_output(
                Some(OutputTarget::Classic(index)),
                catalogue.as_ref().unwrap_or(&self.declarations),
            )?;

            let info = target.plan.profile().size(extra).map_err(|cause| {
                Error::io("measuring UserInfo declarations", self.extent, 0, cause)
            })?;
            let growth = target.admit_user_info(
                snapshot.as_ref(),
                self.compression.as_ref(),
                info,
                tail,
                self.extent,
            )?;
            Ok((snapshot, info, catalogue, growth))
        })()
        .map_err(|error| self.with_progress(target.preflight_error(error)))?;
        self.check_cancelled("accepting coordinated TTree UserInfo")?;
        let (snapshot, info, catalogue, growth) = prepared;
        self.targets.as_mut_slice()[index]
            .as_mut()
            .expect("validated target")
            .accept_user_info(snapshot, info);
        if let Some(catalogue) = catalogue {
            self.declarations = catalogue;
        }
        if let Some(growth) = growth {
            self.compression
                .as_mut()
                .expect("compression workspace")
                .apply(growth);
        }
        Ok(())
    }

    /// Append a mapping to a tree owned by this file writer.
    pub fn append_mapped(
        &mut self,
        dataset: &DatasetHandle,
        mapping: &(impl WriterInputMapping + ?Sized),
    ) -> Result<(), WriteError> {
        self.check_open()?;
        let target = self.target(&dataset.0)?;
        let input = mapping
            .bind()
            .map_err(|error| self.with_progress(target.preflight_error(error)))?;
        self.append_input(dataset, input)
    }

    pub fn append_input(
        &mut self,
        dataset: &DatasetHandle,
        input: WriterInput<'_>,
    ) -> Result<(), WriteError> {
        self.access(&dataset.0, true, |target| target.append_input(input))
    }

    pub fn append_leaflist(
        &mut self,
        dataset: &DatasetHandle,
        columns: &[LeafValues<'_>],
    ) -> Result<(), WriteError> {
        self.access(&dataset.0, true, |target| target.append_leaflist(columns))
    }

    pub fn append_strings(
        &mut self,
        dataset: &DatasetHandle,
        values: &[&[u8]],
    ) -> Result<(), WriteError> {
        self.access(&dataset.0, true, |target| target.append_strings(values))
    }

    pub fn append_records(
        &mut self,
        dataset: &DatasetHandle,
        rows: RecordColumns<'_>,
    ) -> Result<(), WriteError> {
        self.access(&dataset.0, true, |target| target.append_records(rows))
    }

    pub fn write_object(
        &mut self,
        object: &ObjectHandle,
        input: RecordView<'_>,
    ) -> Result<(), WriteError> {
        self.access(&object.0, false, |target| target.write_object(input))
    }

    pub fn write_string(&mut self, object: &ObjectHandle, value: &[u8]) -> Result<(), WriteError> {
        self.access(&object.0, false, |target| target.write_string(value))
    }

    /// Flush one tree's pending basket and release its reusable payload storage.
    pub fn flush_tree(&mut self, dataset: &DatasetHandle) -> Result<(), WriteError> {
        self.access(&dataset.0, false, FileWriter::flush)
    }

    /// Emit an accepted standalone object and release its encoded payload.
    /// Repeating this for an emitted object leaves exactly one key in the file.
    pub fn flush_object(&mut self, object: &ObjectHandle) -> Result<(), WriteError> {
        self.check_open()?;
        let index = check_handle(&self.owner, &object.0)
            .map_err(|error| self.with_progress(error.into()))?;
        let target = self.target(&object.0)?;
        if target.entries != 1 {
            return Err(self.with_progress(target.preflight_error(Error::codec(
                ErrorKind::InvalidRequest,
                "standalone output requires one accepted object",
            ))));
        }
        let keys = self.keys.as_mut_slice();
        let position = keys[..self.key_count].iter().position(|key| {
            matches!(key.as_ref().expect("registered key").target, KeyTarget::Pending(i) if i == index)
        }).expect("registered object key");
        let start = self.extent;
        let mut output = Encoder {
            sink: self.destination.as_mut().expect("writer destination"),
            pos: start,
            base: start,
        };
        let result = write_deferred_key(
            &mut output,
            keys,
            position,
            self.targets.as_mut_slice(),
            self.compression.as_mut(),
        );
        let end = output.pos;
        result.map_err(|error| self.fail(error.into()))?;
        self.extent = end;
        self.flush_destination()
    }

    pub fn flush(&mut self) -> Result<(), WriteError> {
        self.check_open()?;
        for index in 0..self.target_count {
            self.run_target(index, false, FileWriter::flush_and_release_basket)?;
        }
        for index in 0..self.ntuple_count {
            self.run_rntuple(index, false, 0, RNTupleWriter::flush_pending)?;
        }
        self.flush_destination()
    }

    fn flush_destination(&mut self) -> Result<(), WriteError> {
        self.destination
            .as_mut()
            .expect("writer destination")
            .flush()
            .map_err(|cause| {
                self.fail(
                    Error::io("flushing incomplete destination", self.extent, 0, cause).into(),
                )
            })?;
        self.check_cancelled("completing destination flush")
    }

    pub fn finish(mut self) -> Result<MultiFinished<W>, WriteFailure<W>> {
        let result = self.finalize().map_err(|error| self.with_progress(error));
        let progress = self.write_progress();
        let destination = self
            .destination
            .take()
            .expect("writer destination")
            .into_inner();
        match result {
            Ok(entries) => Ok(MultiFinished {
                destination,
                extent: self.extent,
                progress,
                entries,
                rntuple_entries: self
                    .ntuple_receipt
                    .take()
                    .expect("admitted RNTuple receipt"),
                owner: self.owner,
                file_version: encode::file_version(self.extent),
            }),
            Err(error) => Err(WriteFailure {
                destination,
                error,
                progress,
            }),
        }
    }

    pub fn abort(mut self) -> Result<Aborted<W>, WriteFailure<W>> {
        let _ = self.check_open();
        let progress = self.write_progress();
        let destination = self
            .destination
            .take()
            .expect("writer destination")
            .into_inner();
        match self.failure {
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

    fn handle(&self, index: usize) -> Handle {
        Handle {
            owner: self.owner.clone(),
            index,
        }
    }

    fn target(&self, handle: &Handle) -> Result<&FileWriter<W>, WriteError> {
        let index =
            check_handle(&self.owner, handle).map_err(|error| self.with_progress(error.into()))?;
        Ok(self.targets.as_slice()[index]
            .as_ref()
            .expect("validated target"))
    }

    fn access(
        &mut self,
        handle: &Handle,
        counts_entries: bool,
        run: impl FnOnce(&mut FileWriter<W>) -> Result<(), WriteError>,
    ) -> Result<(), WriteError> {
        self.check_open()?;
        let index =
            check_handle(&self.owner, handle).map_err(|error| self.with_progress(error.into()))?;
        if counts_entries {
            let tail = self
                .remaining_output(Some(OutputTarget::Classic(index)), &self.declarations)
                .map_err(|error| self.with_progress(error.into()))?;
            self.targets.as_mut_slice()[index]
                .as_mut()
                .expect("validated target")
                .coordinated_tail = Some(tail);
        }
        self.run_target(index, counts_entries, run)
    }

    fn run_target(
        &mut self,
        index: usize,
        counts_entries: bool,
        run: impl FnOnce(&mut FileWriter<W>) -> Result<(), WriteError>,
    ) -> Result<(), WriteError> {
        let target = self.targets.as_mut_slice()[index]
            .as_mut()
            .expect("validated target");
        target.destination = self.destination.take();
        target.compression = self.compression.take();
        target.extent = self.extent;
        let before = target.entries;
        let result = run(target);
        target.coordinated_tail = None;
        self.destination = target.destination.take();
        self.compression = target.compression.take();
        self.extent = target.extent;
        if counts_entries {
            self.entries += target.entries - before;
        }
        let failed = target.state() == WriterState::Failed;
        result.map_err(|error| {
            if failed {
                self.fail(error)
            } else {
                self.with_progress(error)
            }
        })
    }

    fn add_target(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        branch: &[u8],
        request: TargetRequest<'_>,
        cycle: KeyCycle,
    ) -> Result<Handle, WriteError> {
        self.check_open()?;
        let directory = check_handle(&self.owner, &directory.0)?;
        let mut pending = self.prepare_key(directory, name, b"", request.key_class(), cycle)?;
        let mut target = FileWriter::prepare_target(
            name,
            branch,
            self.budget.clone(),
            self.config,
            request,
            None,
        )?;
        let classes = declarations(
            &self.budget,
            self.declarations.classes.as_slice(),
            target
                .plan
                .profile()
                .classes()
                .chain(target.extra_declarations().iter().flatten().copied()),
        )?;
        let target_growth = grow(&self.budget, &self.targets, self.target_count)?;
        let receipt_growth = target_growth
            .as_ref()
            .map(|storage| BudgetArray::empty_slots(&self.budget, storage.as_slice().len()))
            .transpose()?;
        let declarations = classes.as_ref().unwrap_or(&self.declarations);
        let index_growth = encode::key_bytes(target.key_class(), name, b"", true) as u64;
        let output_growth = index_growth + target.remaining_output()?;
        check_extent(
            self.extent,
            self.remaining_output(None, declarations)? + output_growth,
        )?;
        target.compression = self.compression.take();
        let admission = target.admit_initial_output();
        self.compression = target.compression.take();
        admission?;
        self.check_cancelled("registering output target")?;
        let index = self.target_count;
        pending.key.target = KeyTarget::Pending(index);
        self.insert_key(pending);
        replace_slots(&mut self.targets, target_growth);
        if let Some(receipt) = receipt_growth {
            self.receipt = Some(receipt);
        }
        self.targets.as_mut_slice()[index] = Some(target);
        self.target_count += 1;
        self.index_bytes += index_growth;
        if let Some(classes) = classes {
            self.declarations = classes;
        }
        Ok(self.handle(index))
    }

    fn prepare_key(
        &self,
        directory: usize,
        name: &[u8],
        title: &[u8],
        class: &[u8],
        policy: KeyCycle,
    ) -> Result<PendingKey, Error> {
        if name.is_empty()
            || name.contains(&0)
            || title.len() > i16::MAX as usize
            || encode::key_bytes(class, name, title, true) > i16::MAX as usize
        {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "invalid literal key name or header width",
            ));
        }
        let previous = self.keys.as_slice()[..self.key_count]
            .iter()
            .flatten()
            .filter(|key| key.directory == directory && key.name.as_slice() == name);
        if previous
            .clone()
            .any(|key| matches!(key.target, KeyTarget::Directory))
        {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "key name is already used by a directory",
            ));
        }
        let cycle = match policy {
            KeyCycle::RejectDuplicate if previous.clone().next().is_none() => 1,
            KeyCycle::RejectDuplicate => {
                return Err(Error::codec(
                    ErrorKind::InvalidRequest,
                    "duplicate key name",
                ));
            }
            KeyCycle::Next => previous
                .clone()
                .map(|key| key.cycle)
                .max()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| Error::codec(ErrorKind::InvalidRequest, "key cycle overflow"))?,
            KeyCycle::Exact(cycle)
                if cycle > 0 && previous.clone().all(|key| key.cycle != cycle) =>
            {
                cycle
            }
            KeyCycle::Exact(_) => {
                return Err(Error::codec(
                    ErrorKind::InvalidRequest,
                    "invalid or duplicate exact key cycle",
                ));
            }
        };
        let mut stored_name = self.budget.allocate_buffer(name.len())?;
        stored_name.as_mut_slice().copy_from_slice(name);
        let mut stored_title = self.budget.allocate_buffer(title.len())?;
        stored_title.as_mut_slice().copy_from_slice(title);
        let key = Key {
            name: stored_name,
            title: stored_title,
            directory,
            cycle,
            kept: false,
            seek: 0,
            payload: PayloadSize::raw(0),
            target: KeyTarget::Directory,
        };
        let storage = grow(&self.budget, &self.keys, self.key_count)?
            .map(|keys| {
                let order =
                    BudgetArray::filled(&self.budget, keys.as_slice().len(), 0usize, self.extent)?;
                Ok::<_, Error>(KeyStorage { keys, order })
            })
            .transpose()?;
        Ok(PendingKey { key, storage })
    }

    fn insert_key(&mut self, pending: PendingKey) -> usize {
        if let Some(storage) = pending.storage {
            replace_slots(&mut self.keys, Some(storage.keys));
            self.order = Some(storage.order);
        }
        let position = self.key_count;
        self.keys.as_mut_slice()[position] = Some(pending.key);
        self.key_count += 1;
        position
    }

    fn check_open(&mut self) -> Result<(), WriteError> {
        match &self.failure {
            Some(error) => Err(error.clone()),
            None => self.check_cancelled("continuing coordinated output"),
        }
    }

    fn check_cancelled(&mut self, context: &'static str) -> Result<(), WriteError> {
        self.destination
            .as_ref()
            .expect("writer destination")
            .check(context, self.extent)
            .map_err(|error| self.fail(error.into()))
    }

    fn fail(&mut self, mut error: WriteError) -> WriteError {
        if error.kind == ErrorKind::Cancelled {
            for target in self.targets.as_mut_slice().iter_mut().flatten() {
                target.release_pending();
            }
            for target in self.ntuples.as_mut_slice().iter_mut().flatten() {
                target.release_pending();
            }
            self.order = None;
            self.receipt = None;
            self.ntuple_receipt = None;
            self.compression = None;
        }
        error.progress = Some(progress(
            self.stage,
            self.entries,
            (self.stage != WriteStage::Incomplete).then_some(self.extent),
        ));
        self.failure = Some(error.clone());
        error
    }

    fn with_progress(&self, mut error: WriteError) -> WriteError {
        error.progress = Some(self.write_progress());
        error
    }

    fn write_progress(&self) -> WriteProgress {
        let extent = if self.failure.is_some() && self.stage == WriteStage::Incomplete {
            None
        } else {
            Some(self.extent)
        };
        progress(self.stage, self.entries, extent)
    }

    fn location(&self, key: &Key, seek: u64) -> KeyLocation {
        KeyLocation {
            seek,
            parent: directory_seek(self.keys.as_slice(), key.directory),
            cycle: key.wire_cycle(),
        }
    }

    fn written_classes(&self) -> impl Iterator<Item = &'static metadata::Class> + Clone + '_ {
        self.keys
            .as_slice()
            .iter()
            .flatten()
            .filter_map(|key| match &key.target {
                KeyTarget::Written { declarations, .. } => Some(declarations.as_slice()),
                _ => None,
            })
            .flatten()
            .flatten()
            .copied()
    }

    fn remaining_output(
        &self,
        selected: Option<OutputTarget>,
        catalogue: &Declarations,
    ) -> Result<u64, Error> {
        self.keys.as_slice()[..self.key_count]
            .iter()
            .flatten()
            .filter(|key| key.seek == 0)
            .try_fold(
                self.index_bytes + catalogue.record_bytes + 8,
                |total, key| {
                    let bytes = match key.target {
                        KeyTarget::Pending(index)
                            if Some(OutputTarget::Classic(index)) != selected =>
                        {
                            self.targets.as_slice()[index]
                                .as_ref()
                                .expect("registered target")
                                .remaining_output()?
                        }
                        KeyTarget::RNTuple(index)
                            if Some(OutputTarget::RNTuple(index)) != selected =>
                        {
                            self.ntuples.as_slice()[index]
                                .as_ref()
                                .expect("registered RNTuple")
                                .remaining_output()?
                        }
                        _ => 0,
                    };
                    Ok(total + bytes)
                },
            )
    }

    fn finalize(&mut self) -> Result<BudgetArray<Option<u64>>, WriteError> {
        self.check_open()?;
        let mut entries = self.receipt.take().expect("admitted finish receipt");
        for (position, target) in self.targets.as_slice()[..self.target_count]
            .iter()
            .flatten()
            .enumerate()
        {
            if target.plan.standalone().is_some() {
                if target.entries != 1 {
                    return Err(target.preflight_error(Error::codec(
                        ErrorKind::InvalidRequest,
                        "standalone output requires one accepted object",
                    )));
                }
            } else {
                entries.as_mut_slice()[position] = Some(target.entries);
            }
        }
        let mut workspace = self.order.take().expect("admitted directory order");
        let order = &mut workspace.as_mut_slice()[..self.key_count];
        for (index, position) in order.iter_mut().enumerate() {
            *position = index;
        }
        order.sort_unstable_by(|&left, &right| {
            let left = self.keys.as_slice()[left].as_ref().expect("registered key");
            let right = self.keys.as_slice()[right]
                .as_ref()
                .expect("registered key");
            left.directory
                .cmp(&right.directory)
                .then_with(|| left.name.as_slice().cmp(right.name.as_slice()))
                .then_with(|| right.cycle.cmp(&left.cycle))
        });
        for index in 0..self.target_count {
            self.run_target(index, false, FileWriter::flush_and_release_basket)?;
        }
        self.finish_rntuples()?;
        let result = self.finish_container(order);
        if let Err(error) = result {
            return Err(self.fail(error));
        }
        self.stage = WriteStage::Finalized;
        self.destination
            .as_mut()
            .expect("writer destination")
            .flush()
            .map_err(|cause| {
                self.fail(Error::io("flushing finalized destination", self.extent, 0, cause).into())
            })?;
        self.stage = WriteStage::Flushed;
        if let Some(sync_file) = self.sync_file {
            self.destination
                .as_mut()
                .expect("writer destination")
                .sync(
                    sync_file,
                    "synchronizing finalized destination",
                    self.extent,
                )
                .map_err(|error| self.fail(error.into()))?;
            self.stage = WriteStage::FileSynced;
        }
        self.check_cancelled("completing finalized destination")?;
        Ok(entries)
    }

    fn finish_container(&mut self, order: &[usize]) -> Result<(), WriteError> {
        let keys = self.keys.as_mut_slice();
        let targets = self.targets.as_mut_slice();
        let start = self.extent;
        let mut output = Encoder {
            sink: self.destination.as_mut().expect("writer destination"),
            pos: start,
            base: start,
        };
        for index in 0..self.key_count {
            write_deferred_key(&mut output, keys, index, targets, self.compression.as_mut())?;
        }
        let classes = self.declarations.classes.as_slice();
        let info = output.pos;
        let failure = |cause| Error::io("finalizing multi-object ROOT file", start, 0, cause);
        let info_header =
            encode::key_bytes(b"TList", b"StreamerInfo", b"Doubly linked list", false);
        let info_bytes = self.declarations.record_bytes as usize;
        let catalogue = KeyRecord {
            class: b"TList",
            name: b"StreamerInfo",
            title: b"Doubly linked list",
            decoded: info_bytes - info_header,
            body: KeyBody::SharedStreamerInfo(classes),
        };
        check_extent(
            info,
            (catalogue.header_bytes(info > encode::SMALL_FILE_LIMIT) + catalogue.decoded) as u64,
        )?;
        catalogue.write(&mut output, None)?;
        let info_bytes = (output.pos - info) as u32;
        let mut listed = 0;
        for directory in 0..=self.key_count {
            if directory != 0
                && !matches!(
                    keys[directory - 1].as_ref().expect("registered key").target,
                    KeyTarget::Directory,
                )
            {
                continue;
            }
            let list = order[listed..].partition_point(|&index| {
                keys[index].as_ref().expect("registered key").directory == directory
            });
            let children = &order[listed..listed + list];
            listed += list;
            write_directory(&mut output, directory, children, keys, targets).map_err(failure)?;
        }
        let (free, free_bytes, end) = output.free_list().map_err(failure)?;
        output
            .header(
                end,
                free,
                free_bytes,
                info,
                info_bytes,
                self.config.compression.settings(),
            )
            .and_then(|()| output.seek(end))
            .map_err(failure)?;
        self.extent = end;
        Ok(())
    }
}

fn write_deferred_key<W: Write + Seek>(
    output: &mut Encoder<'_, Output<W>>,
    keys: &mut [Option<Key>],
    position: usize,
    targets: &mut [Option<FileWriter<W>>],
    compression: Option<&mut CompressedOutput>,
) -> Result<(), Error> {
    let key = keys[position].as_ref().expect("registered key");
    let KeyTarget::Pending(index) = key.target else {
        return Ok(());
    };
    if key.seek != 0 {
        return Ok(());
    }
    let location = KeyLocation {
        seek: output.pos,
        parent: directory_seek(keys, key.directory),
        cycle: key.wire_cycle(),
    };
    let target = targets[index].as_mut().expect("registered target");
    let record = target.final_key()?;
    check_extent(
        output.pos,
        (record.header_bytes(location.wide()) + record.decoded) as u64,
    )?;
    let payload = record.write_in(output, location, compression)?;
    let key = keys[position].as_mut().expect("registered key");
    key.seek = location.seek;
    key.payload = payload;
    target.release_payload();
    Ok(())
}

fn write_directory<W: Write + Seek>(
    output: &mut Encoder<'_, Output<W>>,
    directory: usize,
    children: &[usize],
    keys: &[Option<Key>],
    targets: &[Option<FileWriter<W>>],
) -> io::Result<()> {
    let seek = directory_seek(keys, directory);
    let (class, name, name_bytes, parent) = if directory == 0 {
        (
            b"TFile".as_slice(),
            encode::FILE_NAME,
            encode::NAME_BYTES,
            0,
        )
    } else {
        let key = keys[directory - 1].as_ref().expect("registered directory");
        let name = key.name.as_slice();
        let class = b"TDirectory".as_slice();
        let parent = directory_seek(keys, key.directory);
        let location = KeyLocation {
            seek,
            parent,
            cycle: 1,
        };
        (
            class,
            name,
            encode::key_bytes(class, name, b"", location.wide()) as u32,
            parent,
        )
    };
    let list = output.pos;
    let list_location = KeyLocation {
        seek: list,
        parent: seek,
        cycle: 1,
    };
    let padding = if list > encode::SMALL_FILE_LIMIT {
        8
    } else {
        0
    };
    let body = children
        .iter()
        .try_fold(4usize + padding, |bytes, &index| {
            let key = keys[index].as_ref().expect("registered key");
            let location = KeyLocation {
                seek: key.seek,
                parent: seek,
                cycle: key.wire_cycle(),
            };
            bytes.checked_add(encode::key_bytes(
                key.class(targets),
                key.name.as_slice(),
                key.title.as_slice(),
                location.wide(),
            ))
        })
        .ok_or_else(|| io::Error::other("directory key list size overflow"))?;
    let list_bytes = encode::key_bytes(class, name, b"", list_location.wide()) + body;
    check_extent(list, list_bytes as u64).map_err(io::Error::other)?;
    output.key(class, name, b"", list, seek, body)?;
    output.u32(children.len() as u32)?;
    for &index in children {
        let key = keys[index].as_ref().expect("registered key");
        let location = KeyLocation {
            seek: key.seek,
            parent: seek,
            cycle: key.wire_cycle(),
        };
        output.located_key(
            key.class(targets),
            key.name.as_slice(),
            key.title.as_slice(),
            location,
            key.payload,
        )?;
    }
    output.bytes(&[0; 8][..padding])?;
    let end = output.pos;
    output.seek(seek + u64::from(name_bytes))?;
    output.directory_header(DirectoryHeader {
        location: KeyLocation {
            seek,
            parent,
            cycle: 1,
        },
        name_bytes,
        list,
        list_bytes: list_bytes as u32,
    })?;
    output.seek(end)
}

fn directory_seek(keys: &[Option<Key>], directory: usize) -> u64 {
    match directory.checked_sub(1) {
        Some(index) => keys[index].as_ref().expect("registered directory").seek,
        None => encode::BEGIN,
    }
}

fn check_handle(owner: &Rc<Reservation>, handle: &Handle) -> Result<usize, Error> {
    if Rc::ptr_eq(owner, &handle.owner) {
        Ok(handle.index)
    } else {
        Err(Error::codec(
            ErrorKind::InvalidHandle,
            "handle belongs to another writer",
        ))
    }
}

pub(super) fn check_extent(offset: u64, bytes: u64) -> Result<(), Error> {
    if offset
        .checked_add(bytes)
        .is_some_and(|end| end <= encode::MAX_FILE_EXTENT)
    {
        Ok(())
    } else {
        Err(Error::new(
            ErrorKind::InvalidRequest,
            "ROOT writer file extent",
            offset,
            bytes,
        ))
    }
}

fn progress(stage: WriteStage, accepted_entries: u64, extent: Option<u64>) -> WriteProgress {
    WriteProgress {
        stage,
        accepted_entries,
        extent,
    }
}

fn grow<T>(
    budget: &MemoryBudget,
    array: &BudgetArray<Option<T>>,
    count: usize,
) -> Result<Option<BudgetArray<Option<T>>>, Error> {
    if count < array.as_slice().len() {
        return Ok(None);
    }
    let capacity = count
        .checked_mul(2)
        .and_then(|size| size.checked_add(1))
        .ok_or_else(|| Error::codec(ErrorKind::ResourceLimit, "writer index capacity overflow"))?;
    BudgetArray::empty_slots(budget, capacity).map(Some)
}

fn replace_slots<T>(
    array: &mut BudgetArray<Option<T>>,
    replacement: Option<BudgetArray<Option<T>>>,
) {
    if let Some(mut replacement) = replacement {
        for (old, new) in array
            .as_mut_slice()
            .iter_mut()
            .zip(replacement.as_mut_slice())
        {
            *new = old.take();
        }
        *array = replacement;
    }
}

/// Measure, then bind each reachable declaration exactly once against the
/// existing file inventory. Both branches and UserInfo can refer to a class.
pub(super) fn bind_declarations(
    budget: &MemoryBudget,
    profile: metadata::Profile,
    extra: &[Option<&'static metadata::Class>],
    visit: impl Fn(&mut dyn FnMut(&'static metadata::Class) -> Result<(), Error>) -> Result<(), Error>,
) -> Result<Option<Declarations>, Error> {
    let mut count = 0usize;
    visit(&mut |_| {
        count = count
            .checked_add(1)
            .ok_or_else(|| Error::codec(ErrorKind::ResourceLimit, "output class count"))?;
        Ok(())
    })?;
    let mut classes = BudgetArray::empty_slots(budget, count)?;
    let mut slots = classes.as_mut_slice().iter_mut();
    visit(&mut |class| {
        let slot = slots.next().expect("measured declarations");
        if let Some(existing) = profile
            .classes()
            .find(|existing| existing.name == class.name && existing.version == class.version)
        {
            if existing != class {
                return Err(Error::codec(
                    ErrorKind::InvalidRequest,
                    "conflicting output class declaration",
                ));
            }
        } else {
            *slot = Some(class);
        }
        Ok(())
    })?;
    declarations(budget, extra, classes.as_slice().iter().flatten().copied())
}

pub(super) fn declarations(
    budget: &MemoryBudget,
    existing: &[Option<&'static metadata::Class>],
    incoming: impl Iterator<Item = &'static metadata::Class> + Clone,
) -> Result<Option<Declarations>, Error> {
    let mut additional = 0;
    for (position, class) in incoming.clone().enumerate() {
        let mut prior = existing
            .iter()
            .flatten()
            .copied()
            .chain(incoming.clone().take(position));
        match prior.find(|prior| prior.name == class.name && prior.version == class.version) {
            Some(prior) if prior != class => {
                return Err(Error::codec(
                    ErrorKind::InvalidRequest,
                    "conflicting file StreamerInfo declaration",
                ));
            }
            Some(_) => {}
            None => additional += 1,
        }
    }
    if additional == 0 {
        return Ok(None);
    }
    let mut combined = BudgetArray::empty_slots(budget, existing.len() + additional)?;
    combined.as_mut_slice()[..existing.len()].copy_from_slice(existing);
    let mut used = existing.len();
    for class in incoming {
        if !combined.as_slice()[..used]
            .iter()
            .flatten()
            .any(|prior| **prior == *class)
        {
            combined.as_mut_slice()[used] = Some(class);
            used += 1;
        }
    }
    let bytes = combined
        .as_slice()
        .iter()
        .flatten()
        .try_fold(0u64, |bytes, class| {
            bytes.checked_add((std::mem::size_of_val(*class) + class.storage_bytes()) as u64)
        })
        .ok_or_else(|| {
            Error::codec(
                ErrorKind::ResourceLimit,
                "writer declaration capacity overflow",
            )
        })?;
    let scope = budget.reserve_at(bytes, "writer declarations", 0)?;
    let body = metadata::measure_classes(combined.as_slice().iter().flatten().copied())
        .map_err(|cause| Error::io("measuring shared StreamerInfo", 0, 0, cause))?;
    let record_bytes =
        (encode::key_bytes(b"TList", b"StreamerInfo", b"Doubly linked list", false) + body) as u64;
    Ok(Some(Declarations {
        classes: combined,
        record_bytes,
        _scope: scope,
    }))
}
