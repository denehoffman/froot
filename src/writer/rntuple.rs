//! Fixed-schema RNTuple output in an ordinary ROOT file.
mod attributes;
mod composites;
pub(super) mod skim;
mod streamed;
mod wire;

use super::{
    Aborted, Durability, Finished, WriteCompression, WriteError, WriteFailure, WriteProgress,
    WriteStage, WriterState, check_empty, check_supplied_durability,
    compressed::{self, CompressedOutput, KeyBody, KeyRecord},
    encode::{self, Encoder},
    metadata,
    output::Output,
};
use crate::{
    Accounting, BudgetBuffer, CancellationToken, EncodeTarget, EncoderRegistry, Error, ErrorKind,
    FieldValues, MemoryBudget, MetadataClass, ParallelOptions, PrimitiveSlice, PrimitiveType,
    RNTupleColumnId, RNTupleFieldId, RNTuplePhysicalColumn, RNTupleStreamedClass, ReadOptions,
    RecordColumns, Reservation, Schema, Shape,
    resources::BudgetArray,
    rntuple::{CHAR_COLUMN, INDEX64_COLUMN, SWITCH_COLUMN, native::Native},
};
use std::{
    io::{self, Seek, Write},
    rc::Rc,
};
use streamed::StreamedOutput;
use wire::{Blob, Group, PageLocation};

const PAGE_CHECKSUM: usize = size_of::<u64>();
pub(super) const CLASS: &[u8] = b"ROOT::RNTuple";
const INFO_CLASS: &[u8] = b"TList";
const INFO_NAME: &[u8] = b"StreamerInfo";
const INFO_TITLE: &[u8] = b"Doubly linked list";
type FileSync<W> = fn(&mut W) -> io::Result<()>;

/// Explicit owner budget and entry targets for RNTuple pages and clusters.
pub struct RNTupleWriteOptions {
    memory: ReadOptions,
    page_entries: usize,
    cluster_entries: usize,
    compression: WriteCompression,
    parallel_compression: Option<ParallelOptions>,
    durability: Durability,
    cancellation: Option<CancellationToken>,
}

impl RNTupleWriteOptions {
    pub fn new(budget: u64, page_entries: usize, cluster_entries: usize) -> Result<Self, Error> {
        if budget == 0 {
            return Err(invalid("invalid RNTuple writer budget"));
        }
        validate_targets(page_entries, cluster_entries)?;
        Ok(Self {
            memory: ReadOptions::with_budget(budget)?,
            page_entries,
            cluster_entries,
            compression: WriteCompression::Raw,
            parallel_compression: None,
            durability: Durability::Flushed,
            cancellation: None,
        })
    }

    /// Choose page compression. The default is raw storage.
    /// A page uses raw storage if any compression block would fail to shrink.
    /// All pages carry a checksum.
    /// Header, footer, and page-list envelopes are written raw.
    pub fn with_compression(mut self, compression: WriteCompression) -> Self {
        self.compression = compression;
        self
    }

    /// Compress independently framed ROOT page blocks with bounded workers.
    /// Packing values and writing the destination stay on the caller thread.
    pub fn with_parallel_compression(mut self, options: ParallelOptions) -> Self {
        self.parallel_compression = Some(options);
        self
    }

    pub fn with_durability(mut self, durability: Durability) -> Self {
        self.durability = durability;
        self
    }

    pub fn with_cancellation(mut self, token: CancellationToken) -> Self {
        self.cancellation = Some(token);
        self
    }
}

fn validate_targets(page_entries: usize, cluster_entries: usize) -> Result<(), Error> {
    if page_entries == 0
        || !(page_entries..=i32::MAX as usize).contains(&cluster_entries)
        || cluster_entries.div_ceil(page_entries)
            > (wire::MAX_BLOB - wire::page_list_size(1, 0)) / wire::PAGE_LOCATION_SIZE
    {
        return Err(invalid("invalid RNTuple page and cluster targets"));
    }
    Ok(())
}

/// Fixed RNTuple schema and page targets within a coordinated ROOT file.
/// The enclosing writer supplies the budget, compression, and durability.
#[derive(Clone, Copy)]
pub struct RNTupleWriteTarget<'a> {
    pub fields: &'a [RNTupleWriteField<'a>],
    pub page_entries: usize,
    pub cluster_entries: usize,
    pub registry: Option<&'a EncoderRegistry>,
}

/// A top-level native field. Dimensions are ordered outermost to innermost.
/// An empty dimension list declares a scalar.
#[derive(Clone, Copy)]
pub struct RNTupleFieldTarget<'a> {
    pub name: &'a [u8],
    pub primitive: PrimitiveType,
    pub dimensions: &'a [usize],
}

impl RNTupleFieldTarget<'_> {
    fn shape(&self) -> Shape {
        if self.dimensions.is_empty() {
            Shape::Primitive(self.primitive)
        } else {
            Shape::FixedArray(self.primitive)
        }
    }
}

/// A field in a new RNTuple. Byte strings use ROOT's native std::string layout.
#[derive(Clone, Copy)]
pub enum RNTupleWriteField<'a> {
    Native(RNTupleFieldTarget<'a>),
    Bytes(&'a [u8]),
    /// An explicit top-level ROOT-streamed field, written through a qualified Rust encoder.
    Streamed {
        name: &'a [u8],
        class: RNTupleStreamedClass,
    },
    /// A top-level streamed field with an exact, explicitly registered class target.
    CustomStreamed {
        name: &'a [u8],
        target: EncodeTarget<'a>,
    },
    /// A native record with individually named fields and no C++ type identity.
    Record {
        name: &'a [u8],
        fields: &'a [Self],
    },
    /// A native C++ pair, with positional members `_0` and `_1`.
    Pair {
        name: &'a [u8],
        first: &'a Self,
        second: &'a Self,
    },
    /// A native C++ vector. The stored element name is `_0`.
    Sequence {
        name: &'a [u8],
        element: &'a Self,
    },
    /// A native C++ optional.
    Optional {
        name: &'a [u8],
        value: &'a Self,
    },
    /// A native C++ variant. Name alternatives `_0`, `_1`, and so on in order.
    Variant {
        name: &'a [u8],
        alternatives: &'a [Self],
    },
}

impl<'a> RNTupleWriteField<'a> {
    fn name(self) -> &'a [u8] {
        match self {
            Self::Native(native) => native.name,
            Self::Bytes(name) => name,
            Self::Streamed { name, .. }
            | Self::CustomStreamed { name, .. }
            | Self::Record { name, .. }
            | Self::Pair { name, .. }
            | Self::Sequence { name, .. }
            | Self::Optional { name, .. }
            | Self::Variant { name, .. } => name,
        }
    }

    fn shape(self) -> Shape {
        match self {
            Self::Native(native) => native.shape(),
            Self::Bytes(_) => Shape::Bytes,
            Self::Record { .. }
            | Self::Pair { .. }
            | Self::Streamed { .. }
            | Self::CustomStreamed { .. } => Shape::Record,
            Self::Sequence { .. } => Shape::Sequence,
            Self::Optional { .. } => Shape::Optional,
            Self::Variant { .. } => Shape::Variant,
        }
    }

    fn streamed_target(self) -> Option<EncodeTarget<'a>> {
        match self {
            Self::Streamed { class, .. } => {
                Some(EncodeTarget::objectwise(class.name(), class.version()))
            }
            Self::CustomStreamed { target, .. } => Some(target),
            _ => None,
        }
    }

    fn dimensions(self) -> &'a [usize] {
        match self {
            Self::Native(native) => native.dimensions,
            _ => &[],
        }
    }

    fn type_name(self) -> &'a [u8] {
        match self {
            Self::Native(native) => Native::of(native.primitive).name,
            Self::Bytes(_) => b"std::string",
            Self::Streamed { class, .. } => class.name(),
            Self::CustomStreamed { target, .. } => target.name,
            _ => b"",
        }
    }
}

/// Synchronous input for one declared RNTuple field.
#[derive(Clone, Copy)]
pub enum RNTupleInput<'a> {
    Native(FieldValues<'a>),
    Bytes(&'a [&'a [u8]]),
    /// Rows with the members and bases of the declared streamed class.
    Streamed(RecordColumns<'a>),
    /// All member columns, in declaration order, with equal row counts.
    Record(&'a [Self]),
    /// One cumulative offset per row boundary, starting at zero.
    Sequence {
        offsets: &'a [usize],
        elements: &'a Self,
    },
    /// One cumulative child offset per row boundary, advancing once for each present value.
    Optional {
        offsets: &'a [usize],
        values: &'a Self,
    },
    /// One switch per row and compact inputs for the declared alternatives.
    Variant {
        switches: &'a [RNTupleVariantTag],
        alternatives: &'a [Self],
    },
}

/// One variant's state and position in the current append's alternative input.
#[derive(Clone, Copy)]
pub enum RNTupleVariantTag {
    Valueless,
    Present { alternative: usize, index: usize },
}

#[derive(Clone, Copy)]
enum Encoding {
    Native(Native),
    Index,
    Bytes(u16),
    Switch,
}

impl Encoding {
    fn code(self) -> u16 {
        match self {
            Self::Native(native) => native.code,
            Self::Index => INDEX64_COLUMN,
            Self::Bytes(code) => code,
            Self::Switch => SWITCH_COLUMN,
        }
    }

    fn bits(self) -> u16 {
        match self {
            Self::Native(native) => native.bits,
            Self::Index => 64,
            Self::Bytes(_) => 8,
            Self::Switch => 96,
        }
    }
}

type ColumnStorage = BudgetArray<Option<ColumnOutput>>;

struct ColumnOutput {
    field: u32,
    encoding: Encoding,
    elements_per_entry: usize,
    limit: usize,
    pending: BudgetBuffer,
    pending_elements: usize,
    pages: BudgetArray<PageLocation>,
    page_count: usize,
    cluster_elements: u64,
    first_element: u64,
    index_end: u64,
    switch_indexes: Option<BudgetArray<u64>>,
}

/// A supplied destination with a fixed RNTuple schema.
/// Finished output contains checksummed pages. Drop performs no output I/O.
pub struct RNTupleWriter<W> {
    destination: Option<Output<W>>,
    page_compression: PageCompression,
    main: DatasetOutput,
    attributes: BudgetArray<Option<AttributeOutput>>,
    attribute_count: usize,
    info_size: usize,
    extent: u64,
    stage: WriteStage,
    failure: Option<WriteError>,
    sync: Option<FileSync<W>>,
    coordinated_tail: Option<u64>,
    _charge: Reservation,
}

struct PageCompression {
    settings: u32,
    encoder: Option<CompressedOutput>,
}

pub(super) struct PreparedRNTuple<W> {
    pub(super) writer: RNTupleWriter<W>,
    layout: wire::HeaderLayout,
}

impl<W: Write + Seek> PreparedRNTuple<W> {
    pub(super) fn header_bytes(&self) -> u64 {
        (wire::BLOB_KEY + self.layout.bytes) as u64
    }

    pub(super) fn write_header<'a>(
        self,
        output: &mut Encoder<'_, Output<W>>,
        fields: impl ExactSizeIterator<Item = RNTupleWriteField<'a>> + Clone,
    ) -> io::Result<RNTupleWriter<W>> {
        let mut writer = self.writer;
        writer.main.write_header(output, fields, self.layout)?;
        writer.extent = output.pos;
        Ok(writer)
    }
}

#[derive(Clone, Copy)]
struct DatasetConfig {
    page_entries: usize,
    cluster_entries: usize,
    compression: WriteCompression,
    standalone: bool,
}

struct DatasetOutput {
    budget: MemoryBudget,
    schema: Schema,
    columns: ColumnStorage,
    groups: BudgetArray<Group>,
    header: Blob,
    header_checksum: u64,
    page_entries: usize,
    cluster_entries: usize,
    pending_rows: usize,
    composite: bool,
    streamed: Option<StreamedOutput>,
    group_count: usize,
    cluster_start: u64,
    entries: u64,
}

struct AttributeOutput {
    data: DatasetOutput,
    anchor: Blob,
}

#[derive(Clone, Copy)]
struct ExtentBudget {
    position: u64,
    other_finish_bytes: u128,
    link_bytes: usize,
}

impl<W: Write + Seek> RNTupleWriter<W> {
    pub fn new(
        destination: W,
        name: &[u8],
        field: &[u8],
        options: RNTupleWriteOptions,
    ) -> Result<Self, WriteFailure<W>> {
        Self::new_native(
            destination,
            name,
            &[RNTupleFieldTarget {
                name: field,
                primitive: PrimitiveType::I32,
                dimensions: &[],
            }],
            options,
        )
    }

    /// Declare native fields in file and append order before emitting output.
    pub fn new_native(
        destination: W,
        name: &[u8],
        fields: &[RNTupleFieldTarget<'_>],
        options: RNTupleWriteOptions,
    ) -> Result<Self, WriteFailure<W>> {
        Self::open(
            destination,
            name,
            fields.iter().copied().map(RNTupleWriteField::Native),
            options,
            None,
            None,
        )
    }

    /// Provide a synchronization operation for [`Durability::FileSync`].
    /// It runs on the empty destination and again after finalization and flush.
    /// The operation must preserve contents and cursor position.
    pub fn new_with_sync(
        destination: W,
        name: &[u8],
        field: &[u8],
        options: RNTupleWriteOptions,
        sync: FileSync<W>,
    ) -> Result<Self, WriteFailure<W>> {
        Self::new_native_with_sync(
            destination,
            name,
            &[RNTupleFieldTarget {
                name: field,
                primitive: PrimitiveType::I32,
                dimensions: &[],
            }],
            options,
            sync,
        )
    }

    /// Declare native fields and provide a synchronization operation for file sync.
    pub fn new_native_with_sync(
        destination: W,
        name: &[u8],
        fields: &[RNTupleFieldTarget<'_>],
        options: RNTupleWriteOptions,
        sync: FileSync<W>,
    ) -> Result<Self, WriteFailure<W>> {
        Self::open(
            destination,
            name,
            fields.iter().copied().map(RNTupleWriteField::Native),
            options,
            Some(sync),
            None,
        )
    }

    /// Declare fields in append order, using the standard streamed encoder registry.
    pub fn new_fields(
        destination: W,
        name: &[u8],
        fields: &[RNTupleWriteField<'_>],
        options: RNTupleWriteOptions,
    ) -> Result<Self, WriteFailure<W>> {
        Self::open(
            destination,
            name,
            fields.iter().copied(),
            options,
            None,
            None,
        )
    }

    /// Declare fields and prepare each streamed target using the supplied registry.
    pub fn new_fields_with_registry(
        destination: W,
        name: &[u8],
        fields: &[RNTupleWriteField<'_>],
        registry: &EncoderRegistry,
        options: RNTupleWriteOptions,
    ) -> Result<Self, WriteFailure<W>> {
        Self::open(
            destination,
            name,
            fields.iter().copied(),
            options,
            None,
            Some(registry),
        )
    }

    /// Declare fields with an explicit synchronization operation for file sync.
    pub fn new_fields_with_sync(
        destination: W,
        name: &[u8],
        fields: &[RNTupleWriteField<'_>],
        options: RNTupleWriteOptions,
        sync: FileSync<W>,
    ) -> Result<Self, WriteFailure<W>> {
        Self::open(
            destination,
            name,
            fields.iter().copied(),
            options,
            Some(sync),
            None,
        )
    }

    fn open<'t>(
        destination: W,
        name: &[u8],
        fields: impl ExactSizeIterator<Item = RNTupleWriteField<'t>> + Clone,
        mut options: RNTupleWriteOptions,
        sync: Option<FileSync<W>>,
        registry: Option<&EncoderRegistry>,
    ) -> Result<Self, WriteFailure<W>> {
        let mut destination = Output::new(destination, options.cancellation.take());
        let sync = sync.filter(|_| options.durability == Durability::FileSync);
        let open = (|| {
            check_supplied_durability(options.durability, sync.is_some())?;
            check_empty(&mut destination)?;
            let budget = crate::capacity::resolve(options.memory)?;
            let mut encoder = super::open_compression(
                &budget,
                options.compression,
                options.parallel_compression,
            )?;
            let prepared = Self::prepare_dataset(
                name,
                fields.clone(),
                &budget,
                DatasetConfig {
                    page_entries: options.page_entries,
                    cluster_entries: options.cluster_entries,
                    compression: options.compression,
                    standalone: true,
                },
                registry,
            )?;
            prepared.writer.admit_compression(encoder.as_mut(), 0)?;
            if let Some(sync) = sync {
                destination.sync(
                    sync,
                    "checking supplied destination synchronization support",
                    0,
                )?;
            }
            Ok((prepared, encoder))
        })();
        let (prepared, encoder) = match open {
            Ok(ready) => ready,
            Err(error) => return Err(open_failure(destination, error, WriteStage::Untouched)),
        };
        let mut output = Encoder {
            sink: &mut destination,
            pos: 0,
            base: 0,
        };
        let opened = output
            .prefix(0)
            .and_then(|()| prepared.write_header(&mut output, fields));
        let mut writer = match opened {
            Ok(writer) => writer,
            Err(cause) => {
                let error = Error::io("writing RNTuple file header", output.pos, 0, cause);
                let stage = destination.bootstrap_stage(&error);
                return Err(open_failure(destination, error, stage));
            }
        };
        writer.destination = Some(destination);
        writer.page_compression.encoder = encoder;
        writer.sync = sync;
        if let Err(error) = writer.check_open("completing RNTuple writer creation") {
            let progress = writer.progress(true);
            return Err(WriteFailure {
                destination: writer.destination.take().unwrap().into_inner(),
                error,
                progress,
            });
        }
        Ok(writer)
    }

    pub(super) fn prepare_coordinated(
        name: &[u8],
        target: RNTupleWriteTarget<'_>,
        budget: &MemoryBudget,
        compression: WriteCompression,
    ) -> Result<PreparedRNTuple<W>, Error> {
        validate_targets(target.page_entries, target.cluster_entries)?;
        Self::prepare_dataset(
            name,
            target.fields.iter().copied(),
            budget,
            DatasetConfig {
                page_entries: target.page_entries,
                cluster_entries: target.cluster_entries,
                compression,
                standalone: false,
            },
            target.registry,
        )
    }

    fn prepare_dataset<'t>(
        name: &[u8],
        fields: impl ExactSizeIterator<Item = RNTupleWriteField<'t>> + Clone,
        budget: &MemoryBudget,
        config: DatasetConfig,
        registry: Option<&EncoderRegistry>,
    ) -> Result<PreparedRNTuple<W>, Error> {
        let valid = |name: &[u8]| std::str::from_utf8(name).is_ok_and(crate::rntuple::valid_name);
        if name.len() > i16::MAX as usize
            || encode::key_bytes(CLASS, name, b"", true) > i16::MAX as usize
            || fields.len() == 0
            || !valid(name)
            || fields
                .clone()
                .any(|field| field.name().len() > wire::MAX_BLOB || !valid(field.name()))
        {
            return Err(invalid("invalid RNTuple dataset or field names"));
        }
        let (mut main, layout) = DatasetOutput::prepare(
            budget,
            name,
            fields,
            config.page_entries,
            config.cluster_entries,
            registry,
            false,
        )?;
        let attributes = BudgetArray::empty_slots(budget, 0)?;
        // The coordinated owner's target slots already charge inline state.
        let mut bytes = size_of::<xxhash_rust::xxh3::Xxh3>() + wire::ANCHOR_SIZE;
        let info_size = if config.standalone {
            if let Some(streamed) = &mut main.streamed {
                streamed.declarations.release();
            }
            bytes += size_of::<Self>() - size_of::<Option<W>>();
            metadata::measure_classes(std::iter::empty())
                .map_err(|cause| Error::io("measuring RNTuple StreamerInfo", 0, 0, cause))?
        } else {
            0
        };
        let charge = budget.reserve(bytes as u64)?;
        Ok(PreparedRNTuple {
            writer: Self {
                destination: None,
                page_compression: PageCompression {
                    settings: config.compression.settings(),
                    encoder: None,
                },
                main,
                attributes,
                attribute_count: 0,
                info_size,
                extent: 0,
                stage: WriteStage::Incomplete,
                failure: None,
                sync: None,
                coordinated_tail: None,
                _charge: charge,
            },
            layout,
        })
    }

    pub(super) fn admit_compression(
        &self,
        encoder: Option<&mut CompressedOutput>,
        position: u64,
    ) -> Result<(), Error> {
        if let Some(encoder) = encoder {
            encoder.apply(encoder.reserve(
                &self.main.budget,
                self.main.max_page_bytes(),
                0,
                position,
            )?);
        }
        Ok(())
    }

    pub(super) fn with_destination<T>(
        &mut self,
        destination: &mut Option<Output<W>>,
        compression: &mut Option<CompressedOutput>,
        extent: &mut u64,
        tail: u64,
        run: impl FnOnce(&mut Self) -> Result<T, WriteError>,
    ) -> Result<T, WriteError> {
        self.destination = destination.take();
        self.page_compression.encoder = compression.take();
        self.extent = *extent;
        self.coordinated_tail = Some(tail);
        let result = run(self);
        *destination = self.destination.take();
        *compression = self.page_compression.encoder.take();
        *extent = self.extent;
        self.coordinated_tail = None;
        result
    }

    pub fn schema(&self) -> &Schema {
        &self.main.schema
    }

    pub(super) fn declarations(
        &self,
    ) -> impl Iterator<Item = &'static metadata::Class> + Clone + '_ {
        self.main
            .streamed
            .iter()
            .flat_map(|streamed| streamed.declarations.as_slice().iter().flatten().copied())
    }

    /// Inspect the encoding and leaf field ID of every physical column in storage order.
    pub fn physical_columns(&self) -> impl ExactSizeIterator<Item = RNTuplePhysicalColumn> {
        self.main
            .columns
            .as_slice()
            .iter()
            .enumerate()
            .map(|(id, column)| {
                let column = column.as_ref().expect("initialized RNTuple column");
                physical_column(id, column.field, column.encoding)
            })
    }

    pub fn state(&self) -> WriterState {
        if self.failure.is_some() {
            WriterState::Failed
        } else {
            WriterState::Open
        }
    }

    pub fn entries(&self) -> u64 {
        self.main.entries
    }

    pub fn accounting(&self) -> Accounting {
        self.main.budget.snapshot()
    }

    pub fn memory_budget(&self) -> MemoryBudget {
        self.main.budget.clone()
    }

    fn progress(&self, failed: bool) -> WriteProgress {
        WriteProgress {
            stage: self.stage,
            accepted_entries: self.main.entries,
            extent: (!(failed && self.stage == WriteStage::Incomplete)).then_some(self.extent),
        }
    }

    fn wrap(&self, error: Error, failed: bool) -> WriteError {
        self.wrap_with_schema(error, failed, self.main.schema.clone())
    }

    fn wrap_with_schema(&self, error: Error, failed: bool, schema: Schema) -> WriteError {
        WriteError {
            error: Rc::new(error),
            schema: Some(schema),
            progress: Some(self.progress(failed)),
        }
    }

    fn fail(&mut self, error: Error) -> WriteError {
        self.fail_with_schema(error, self.main.schema.clone())
    }

    fn fail_with_schema(&mut self, error: Error, schema: Schema) -> WriteError {
        if error.kind == ErrorKind::Cancelled {
            self.release_pending();
        }
        let error = self.wrap_with_schema(error, true, schema);
        self.failure = Some(error.clone());
        error
    }

    pub(super) fn release_pending(&mut self) {
        self.page_compression.encoder = None;
        self.main.release_work();
        self.attributes.release();
    }

    fn check_open(&mut self, context: &'static str) -> Result<(), WriteError> {
        self.check_open_for(context, None)
    }

    fn check_open_for(
        &mut self,
        context: &'static str,
        attribute: Option<usize>,
    ) -> Result<(), WriteError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        self.destination
            .as_ref()
            .expect("RNTuple destination")
            .check(context, self.extent)
            .map_err(|error| {
                let schema = attribute
                    .map_or(&self.main, |index| {
                        &self.attributes.as_slice()[index].as_ref().unwrap().data
                    })
                    .schema
                    .clone();
                self.fail_with_schema(error, schema)
            })
    }

    fn write_dataset<T>(
        &mut self,
        attribute: Option<usize>,
        write: impl FnOnce(
            &mut DatasetOutput,
            &mut Encoder<'_, Output<W>>,
            &mut PageCompression,
        ) -> Result<T, Error>,
    ) -> Result<T, WriteError> {
        let data = match attribute {
            Some(index) => &mut self.attributes.as_mut_slice()[index].as_mut().unwrap().data,
            None => &mut self.main,
        };
        let page_compression = &mut self.page_compression;
        let destination = self.destination.as_mut().expect("RNTuple destination");
        let result = write_at_extent(destination, &mut self.extent, |output| {
            write(data, output, page_compression)
        });
        match result {
            Ok(value) => Ok(value),
            Err(error) => {
                let schema = data.schema.clone();
                Err(self.fail_with_schema(error, schema))
            }
        }
    }

    /// Synchronously accept values from a single declared i32 scalar field.
    pub fn append(&mut self, values: &[i32]) -> Result<(), WriteError> {
        self.append_fields(&[FieldValues::Scalar(PrimitiveSlice::I32(values))])
    }

    /// Append equal-length native scalar or fixed array fields in declaration order.
    pub fn append_fields(&mut self, input: &[FieldValues<'_>]) -> Result<(), WriteError> {
        self.append_inputs(input.iter().copied().map(RNTupleInput::Native))
    }

    /// Append every declared field in order, with lengths explicit for byte strings.
    pub fn append_columns(&mut self, input: &[RNTupleInput<'_>]) -> Result<(), WriteError> {
        self.append_inputs(input.iter().copied())
    }

    fn append_inputs<'v>(
        &mut self,
        input: impl ExactSizeIterator<Item = RNTupleInput<'v>> + Clone,
    ) -> Result<(), WriteError> {
        self.check_open("appending RNTuple entries")?;
        let rows = if self.main.composite {
            composites::input_rows(self.main.schema.fields(), input.clone())
        } else {
            self.main.input_rows(
                self.destination.as_ref().expect("RNTuple destination"),
                self.extent,
                input.clone(),
            )
        }
        .map_err(|error| {
            if error.kind == ErrorKind::Cancelled {
                self.fail(error)
            } else {
                self.wrap(error, false)
            }
        })?;
        if rows == 0 {
            return Ok(());
        }
        let extent = self.extent_budget(None);
        let planned = if self.main.composite {
            self.main.admit_composite(input.clone(), rows, extent)
        } else {
            self.main.admit_append(rows, extent, input.clone())
        };
        planned.map_err(|error| self.wrap(error, false))?;
        self.write_dataset(None, |main, output, compression| {
            if main.composite {
                main.append_composite(output, compression, input, rows)
            } else {
                main.append_admitted(output, compression, input, rows)
            }
        })?;
        self.check_open("completing RNTuple append")
    }

    fn flush_destination(&mut self) -> Result<(), WriteError> {
        self.destination
            .as_mut()
            .expect("RNTuple destination")
            .flush()
            .map_err(|cause| {
                self.fail(Error::io(
                    "flushing RNTuple destination",
                    self.extent,
                    0,
                    cause,
                ))
            })
    }

    /// Seal pending clusters in the main dataset and its sets, then flush the sink.
    /// Readback requires a successful `finish`.
    pub fn flush(&mut self) -> Result<(), WriteError> {
        self.flush_pending()?;
        self.flush_destination()?;
        self.check_open("completing RNTuple flush")
    }

    pub(super) fn flush_pending(&mut self) -> Result<(), WriteError> {
        self.check_open("flushing RNTuple writer")?;
        self.write_dataset(None, DatasetOutput::seal_cluster)?;
        for index in 0..self.attribute_count {
            self.write_dataset(Some(index), DatasetOutput::seal_cluster)?;
        }
        Ok(())
    }

    pub(super) fn finalize_dataset(&mut self) -> Result<[u8; wire::ANCHOR_SIZE], WriteError> {
        self.check_open("finishing RNTuple dataset")?;
        self.write_dataset(None, DatasetOutput::seal_cluster)?;
        for index in 0..self.attribute_count {
            let anchor = self.write_dataset(Some(index), |data, output, compression| {
                data.seal_cluster(output, compression)?;
                let footer = data.write_footer(output, std::iter::empty())?;
                let start = output.pos;
                wire::hidden_anchor(output, data.schema.dataset_name(), data.header, footer)
                    .map_err(|cause| Error::io("writing linked RNTuple anchor", start, 0, cause))
            })?;
            self.attributes.as_mut_slice()[index]
                .as_mut()
                .unwrap()
                .anchor = anchor;
        }
        let attributes = &self.attributes.as_slice()[..self.attribute_count];
        let main = &self.main;
        let destination = self.destination.as_mut().expect("RNTuple destination");
        let footer = write_at_extent(destination, &mut self.extent, |output| {
            main.write_footer(
                output,
                attributes.iter().map(|set| {
                    let set = set.as_ref().expect("admitted attribute set");
                    (set.data.schema.dataset_name(), set.anchor)
                }),
            )
        })
        .map_err(|error| self.fail(error))?;
        Ok(wire::anchor(self.main.header, footer))
    }

    fn finalize(&mut self) -> Result<(), WriteError> {
        let anchor = self.finalize_dataset()?;
        let key = KeyRecord {
            class: CLASS,
            name: self.main.schema.dataset_name(),
            title: b"",
            decoded: anchor.len(),
            body: KeyBody::Object(&anchor),
        };
        let catalogue = KeyRecord {
            class: INFO_CLASS,
            name: INFO_NAME,
            title: INFO_TITLE,
            decoded: self.info_size,
            body: KeyBody::SharedStreamerInfo(&[]),
        };
        self.extent = compressed::finalize(
            self.destination.as_mut().expect("RNTuple destination"),
            self.extent,
            &key,
            &catalogue,
            None,
            0,
        )
        .map_err(|error| self.fail(error))?;
        self.stage = WriteStage::Finalized;
        Ok(())
    }

    fn complete(&mut self) -> Result<(), WriteError> {
        self.check_open("finishing RNTuple output")?;
        self.finalize()?;
        self.flush_destination()?;
        self.stage = WriteStage::Flushed;
        if let Some(sync) = self.sync {
            self.destination
                .as_mut()
                .expect("RNTuple destination")
                .sync(
                    sync,
                    "synchronizing finalized RNTuple destination",
                    self.extent,
                )
                .map_err(|error| self.fail(error))?;
            self.stage = WriteStage::FileSynced;
        }
        self.check_open("completing finalized RNTuple")
    }

    pub fn finish(mut self) -> Result<Finished<W>, WriteFailure<W>> {
        let result = self.complete();
        let progress = self.progress(result.is_err());
        let destination = self
            .destination
            .take()
            .expect("RNTuple destination")
            .into_inner();
        match result {
            Ok(()) => Ok(Finished {
                destination,
                entries: self.main.entries,
                extent: self.extent,
                progress,
                schema: self.main.schema,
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
        let result = self.check_open("aborting RNTuple output");
        let progress = self.progress(result.is_err());
        let destination = self
            .destination
            .take()
            .expect("RNTuple destination")
            .into_inner();
        match result {
            Ok(()) => Ok(Aborted {
                destination,
                progress,
            }),
            Err(error) => Err(WriteFailure {
                destination,
                error,
                progress,
            }),
        }
    }
}

fn write_at_extent<W, T>(
    destination: &mut Output<W>,
    extent: &mut u64,
    write: impl FnOnce(&mut Encoder<'_, Output<W>>) -> Result<T, Error>,
) -> Result<T, Error> {
    let mut output = Encoder {
        sink: destination,
        pos: *extent,
        base: *extent,
    };
    let result = write(&mut output);
    *extent = output.pos;
    result
}

impl DatasetOutput {
    fn dictionary(&self) -> &[u8] {
        self.streamed
            .as_ref()
            .map_or(&[], |state| state.dictionary.as_slice())
    }

    fn footer_bytes(&self, groups: u128) -> u128 {
        wire::footer_size(0, self.dictionary().len()) as u128 + groups * wire::GROUP_SIZE as u128
    }

    fn pending_footer_bytes(&self) -> u128 {
        let groups = self.group_count + usize::from(self.entries != self.cluster_start);
        self.footer_bytes(groups as u128)
    }

    fn finish_bytes(&self) -> u128 {
        let footer = wire::BLOB_KEY as u128 + self.pending_footer_bytes();
        if self.entries == self.cluster_start {
            return footer;
        }
        let mut bytes = 0u128;
        let mut pages = 0u128;
        for column in self.columns.as_slice().iter().flatten() {
            pages += column.page_count as u128;
            if column.pending_elements != 0 {
                bytes += (wire::BLOB_KEY + PAGE_CHECKSUM) as u128
                    + crate::rntuple::native::packed_bytes(
                        column.encoding.bits(),
                        column.pending_elements as u64,
                    ) as u128;
                pages += 1;
            }
        }
        footer
            + bytes
            + (wire::BLOB_KEY + wire::page_list_size(self.columns.as_slice().len(), 0)) as u128
            + pages * wire::PAGE_LOCATION_SIZE as u128
    }

    fn max_page_bytes(&self) -> usize {
        self.columns
            .as_slice()
            .iter()
            .flatten()
            .map(|column| column.pending.len())
            .max()
            .unwrap_or(0)
    }

    fn write_footer<'a, W: Write + Seek>(
        &self,
        output: &mut Encoder<'_, W>,
        links: impl ExactSizeIterator<Item = (&'a [u8], Blob)> + Clone,
    ) -> Result<Blob, Error> {
        let start = output.pos;
        wire::footer(
            output,
            self.header_checksum,
            &self.groups.as_slice()[..self.group_count],
            self.dictionary(),
            links,
        )
        .map_err(|cause| Error::io("writing RNTuple footer", start, 0, cause))
    }

    fn release_work(&mut self) {
        for column in self.columns.as_mut_slice().iter_mut().flatten() {
            column.pending.release();
            column.pages.release();
            column.switch_indexes = None;
        }
        self.groups.release();
        self.streamed = None;
    }

    fn prepare<'t>(
        budget: &MemoryBudget,
        name: &[u8],
        fields: impl ExactSizeIterator<Item = RNTupleWriteField<'t>> + Clone,
        page_entries: usize,
        cluster_entries: usize,
        registry: Option<&EncoderRegistry>,
        empty_attribute_record: bool,
    ) -> Result<(Self, wire::HeaderLayout), Error> {
        let composite = fields.clone().any(|field| {
            field.streamed_target().is_none()
                && matches!(
                    field.shape(),
                    Shape::Record | Shape::Sequence | Shape::Optional | Shape::Variant
                )
        });
        if composite {
            composites::validate_targets(fields.clone(), empty_attribute_record)?;
        }
        let streamed = StreamedOutput::prepare(budget, fields.clone(), registry)?;
        let columns = prepare_columns(
            fields.clone(),
            budget,
            page_entries,
            cluster_entries,
            composite,
        )?;
        let layout = wire::header_layout(name, fields.clone())
            .ok_or_else(|| invalid("RNTuple header exceeds one blob"))?;
        let schema = if composite {
            composites::schema(budget, name, fields.clone())?
        } else {
            Schema::build_graph(
                budget,
                name,
                &[],
                fields.clone().enumerate().map(|(index, field)| {
                    (
                        field.name(),
                        Some(field.shape()),
                        streamed
                            .as_ref()
                            .and_then(|streamed| streamed.encoder(index))
                            .map(|encoder| {
                                let class = encoder.target();
                                MetadataClass {
                                    name: class.name(),
                                    version: class.version(),
                                    checksum: Some(class.checksum()),
                                }
                            })
                            .into_iter(),
                        None,
                        field.dimensions().iter().copied(),
                        None,
                    )
                }),
                std::iter::once((0, fields.len())),
            )?
        };
        let schema = if let Some(streamed) = &streamed {
            schema.attach_record_fields(budget, streamed.schemas())?
        } else {
            schema
        };
        let groups = BudgetArray::filled(budget, 0, Group::default(), 0)?;
        Ok((
            Self {
                budget: budget.clone(),
                schema,
                columns,
                groups,
                header: Blob::default(),
                header_checksum: 0,
                page_entries,
                cluster_entries,
                pending_rows: 0,
                composite,
                streamed,
                group_count: 0,
                cluster_start: 0,
                entries: 0,
            },
            layout,
        ))
    }

    fn write_header<'t, W: Write + Seek>(
        &mut self,
        output: &mut Encoder<'_, W>,
        fields: impl ExactSizeIterator<Item = RNTupleWriteField<'t>> + Clone,
        layout: wire::HeaderLayout,
    ) -> io::Result<()> {
        (self.header, self.header_checksum) = wire::header(
            output,
            self.schema.dataset_name(),
            fields,
            layout,
            self.streamed.as_ref(),
        )?;
        Ok(())
    }

    fn admit_append<'v>(
        &mut self,
        count: usize,
        extent: ExtentBudget,
        input: impl Iterator<Item = RNTupleInput<'v>>,
    ) -> Result<(), Error> {
        let file_limit = |context| Error::new(ErrorKind::Unsupported, context, extent.position, 0);
        let open_rows = (self.entries - self.cluster_start) as usize;
        let eventual_cluster_rows = open_rows as u128 + count as u128;
        let cluster_target = self.cluster_entries as u128;
        let page_target = self.page_entries as u128;
        let clusters = eventual_cluster_rows.div_ceil(cluster_target);
        let planned_row_pages = (eventual_cluster_rows / cluster_target)
            * cluster_target.div_ceil(page_target)
            + (eventual_cluster_rows % cluster_target).div_ceil(page_target);
        let columns = self.columns.as_slice();
        let mut growth = None;
        let mut columns_iter = columns
            .iter()
            .enumerate()
            .map(|(i, slot)| (i, slot.as_ref().unwrap()));
        let mut page_bytes = 0u128;
        let mut total_pages = 0u128;
        let mut max_pages_in_cluster = 0u128;
        let list_base = wire::page_list_size(columns.len(), 0);
        let page_limit = ((wire::MAX_BLOB - list_base) / wire::PAGE_LOCATION_SIZE) as u128;
        let page_key = (wire::BLOB_KEY + PAGE_CHECKSUM) as u128;
        for (field, values) in input.enumerate() {
            let (_, fixed) = columns_iter.next().unwrap();
            let packed = |rows: u128| {
                (rows * fixed.elements_per_entry as u128 * u128::from(fixed.encoding.bits()))
                    .div_ceil(8)
            };
            let cluster_bytes = |rows: u128| {
                (rows / page_target) * packed(page_target) + packed(rows % page_target)
            };
            let remaining = (eventual_cluster_rows / cluster_target)
                * cluster_bytes(cluster_target)
                + cluster_bytes(eventual_cluster_rows % cluster_target)
                - fixed.page_count as u128 * packed(page_target);
            page_bytes += (planned_row_pages - fixed.page_count as u128) * page_key + remaining;
            total_pages += planned_row_pages;
            max_pages_in_cluster += cluster_target.div_ceil(page_target);
            let plan = match values {
                RNTupleInput::Bytes(values) => {
                    let (index, column) = columns_iter.next().unwrap();
                    let lengths = values.iter().map(|value| value.len());
                    Some((
                        index,
                        column,
                        plan_byte_values(column, lengths, open_rows, self.cluster_entries),
                    ))
                }
                RNTupleInput::Streamed(records) => {
                    let (index, column) = columns_iter.next().unwrap();
                    let capacity = self
                        .streamed
                        .as_ref()
                        .expect("bound streamed fields")
                        .encoder(field)
                        .expect("admitted streamed field")
                        .encoded_capacity();
                    let lengths = std::iter::repeat_n(capacity, records.len());
                    Some((
                        index,
                        column,
                        plan_byte_values(column, lengths, open_rows, self.cluster_entries),
                    ))
                }
                _ => None,
            };
            if let Some((index, column, plan)) = plan {
                page_bytes +=
                    plan.remaining_bytes + (plan.pages - column.page_count as u128) * page_key;
                total_pages += plan.pages;
                max_pages_in_cluster += plan.maximum;
                if max_pages_in_cluster > page_limit {
                    return Err(file_limit("RNTuple page locations exceed one blob"));
                }
                let required = plan.maximum as usize;
                if required > column.pages.as_slice().len() {
                    let mut replacement = BudgetArray::filled(
                        &self.budget,
                        required,
                        PageLocation::default(),
                        extent.position,
                    )?;
                    replacement.as_mut_slice()[..column.page_count]
                        .copy_from_slice(&column.pages.as_slice()[..column.page_count]);
                    if growth.is_none() {
                        growth = Some(BudgetArray::empty_slots(&self.budget, columns.len())?);
                    }
                    growth
                        .as_mut()
                        .expect("admitted index growth")
                        .as_mut_slice()[index] = Some(replacement);
                }
            }
        }
        if max_pages_in_cluster > page_limit {
            return Err(file_limit("RNTuple page locations exceed one blob"));
        }
        let page_lists = clusters * (wire::BLOB_KEY + list_base) as u128
            + total_pages * wire::PAGE_LOCATION_SIZE as u128;
        self.admit_extents(extent, page_bytes, page_lists, clusters)?;
        if let Some(mut growth) = growth {
            for (column, replacement) in self
                .columns
                .as_mut_slice()
                .iter_mut()
                .zip(growth.as_mut_slice())
            {
                if let Some(replacement) = replacement.take() {
                    column.as_mut().unwrap().pages = replacement;
                }
            }
        }
        Ok(())
    }

    fn admit_extents(
        &mut self,
        extent: ExtentBudget,
        page_bytes: u128,
        page_lists: u128,
        clusters: u128,
    ) -> Result<(), Error> {
        let file_limit = |context| Error::new(ErrorKind::Unsupported, context, extent.position, 0);
        let total_groups = self.group_count as u128 + clusters;
        let footer_bytes = self.footer_bytes(total_groups) + extent.link_bytes as u128;
        let end = u128::from(extent.position)
            + page_bytes
            + page_lists
            + footer_bytes
            + wire::BLOB_KEY as u128
            + extent.other_finish_bytes;
        if end > u128::from(encode::MAX_FILE_EXTENT) || footer_bytes > wire::MAX_BLOB as u128 {
            return Err(file_limit(
                "RNTuple output exceeds the supported file or footer extent",
            ));
        }
        let need = total_groups as usize;
        let capacity = self.groups.as_slice().len();
        if need > capacity {
            let grow = need.max(capacity.saturating_mul(2));
            let allocate = |capacity| {
                BudgetArray::filled(&self.budget, capacity, Group::default(), extent.position)
            };
            let mut replacement = match allocate(grow) {
                Err(error) if error.kind == ErrorKind::ResourceLimit && grow > need => {
                    allocate(need)?
                }
                result => result?,
            };
            replacement.as_mut_slice()[..self.group_count]
                .copy_from_slice(&self.groups.as_slice()[..self.group_count]);
            self.groups = replacement;
        }
        Ok(())
    }

    fn input_rows<'v, W>(
        &self,
        destination: &Output<W>,
        position: u64,
        input: impl ExactSizeIterator<Item = RNTupleInput<'v>>,
    ) -> Result<usize, Error> {
        if input.len() != self.schema.len() {
            return Err(invalid("RNTuple append requires every declared field"));
        }
        let bad =
            || invalid("RNTuple input shape, primitive or row count differs from its declaration");
        let mut rows = None;
        for (index, (field, values)) in self.schema.fields().zip(input).enumerate() {
            let current = match (field.shape().unwrap(), values) {
                (Shape::Record, RNTupleInput::Streamed(records)) => {
                    let encoder = self
                        .streamed
                        .as_ref()
                        .and_then(|streamed| streamed.encoder(index))
                        .ok_or_else(bad)?;
                    if !records.compatible(encoder.schema()) {
                        return Err(bad());
                    }
                    for row in 0..records.len() {
                        destination.check("validating ROOT-streamed RNTuple input", position)?;
                        let entry = self.entries.saturating_add(row as u64);
                        encoder
                            .preflight(records.row(row)?)
                            .map_err(|error| with_encode_entry(error, entry))?;
                    }
                    records.len()
                }
                (Shape::Bytes, RNTupleInput::Bytes(values)) => values.len(),
                (Shape::Primitive(kind), RNTupleInput::Native(FieldValues::Scalar(values)))
                    if values.kind() == kind =>
                {
                    values.len()
                }
                (
                    Shape::FixedArray(kind),
                    RNTupleInput::Native(FieldValues::FixedArray { dimensions, values }),
                ) if values.kind() == kind && field.dimensions() == Some(dimensions) => {
                    let per_row: usize = dimensions.iter().product();
                    if !values.len().is_multiple_of(per_row) {
                        return Err(bad());
                    }
                    values.len() / per_row
                }
                _ => return Err(bad()),
            };
            if rows.is_some_and(|rows| rows != current) {
                return Err(bad());
            }
            rows = Some(current);
        }
        Ok(rows.expect("nonempty fixed RNTuple schema"))
    }

    fn append_admitted<'v, W: Write + Seek>(
        &mut self,
        output: &mut Encoder<'_, Output<W>>,
        compression: &mut PageCompression,
        input: impl Iterator<Item = RNTupleInput<'v>> + Clone,
        rows: usize,
    ) -> Result<(), Error> {
        let mut consumed = 0;
        while consumed < rows {
            output.sink.check("encoding RNTuple pages", output.pos)?;
            let cluster_rows = (self.entries - self.cluster_start) as usize;
            let take = (rows - consumed)
                .min(self.page_entries - self.pending_rows)
                .min(self.cluster_entries - cluster_rows);
            let mut columns = self.columns.as_mut_slice().iter_mut().flatten();
            for (field, values) in input.clone().enumerate() {
                let primary = columns.next().unwrap();
                match values {
                    RNTupleInput::Native(values) => {
                        let per_row = primary.elements_per_entry;
                        let values = values
                            .parts()
                            .1
                            .range(consumed * per_row..(consumed + take) * per_row);
                        let Encoding::Native(native) = primary.encoding else {
                            unreachable!("bound native column")
                        };
                        native.pack(
                            primary.pending.as_mut_slice(),
                            primary.pending_elements,
                            values,
                        );
                        primary.pending_elements += take * per_row;
                        primary.cluster_elements += (take * per_row) as u64;
                    }
                    RNTupleInput::Bytes(values) => {
                        let data = columns.next().unwrap();
                        for value in &values[consumed..consumed + take] {
                            primary.append_flat_bytes(output, compression, data, value)?;
                        }
                    }
                    RNTupleInput::Streamed(records) => {
                        let data = columns.next().unwrap();
                        let streamed = self.streamed.as_mut().expect("bound streamed fields");
                        for row in consumed..consumed + take {
                            let entry = self.entries + (row - consumed) as u64;
                            let body = streamed
                                .encode(field, records.row(row)?)
                                .map_err(|error| with_encode_entry(error, entry))?;
                            primary.append_flat_bytes(output, compression, data, body)?;
                        }
                    }
                    _ => unreachable!("bound flat RNTuple input"),
                }
            }
            self.pending_rows += take;
            self.entries += take as u64;
            consumed += take;
            if cluster_rows + take == self.cluster_entries {
                self.seal_cluster(output, compression)?;
            } else if self.pending_rows == self.page_entries {
                self.seal_pages(output, compression, false)?;
            }
        }
        Ok(())
    }

    fn seal_pages<W: Write + Seek>(
        &mut self,
        output: &mut Encoder<'_, Output<W>>,
        compression: &mut PageCompression,
        include_bytes: bool,
    ) -> Result<(), Error> {
        for column in self.columns.as_mut_slice().iter_mut().flatten() {
            if include_bytes || !matches!(column.encoding, Encoding::Bytes(_)) {
                column.seal(output, compression)?;
            }
        }
        self.pending_rows = 0;
        Ok(())
    }

    fn seal_cluster<W: Write + Seek>(
        &mut self,
        output: &mut Encoder<'_, Output<W>>,
        compression: &mut PageCompression,
    ) -> Result<(), Error> {
        let entries = self.entries - self.cluster_start;
        if entries == 0 {
            return Ok(());
        }
        self.seal_pages(output, compression, true)?;
        let start = output.pos;
        let page_list = wire::page_list(
            output,
            self.header_checksum,
            self.cluster_start,
            entries,
            compression.settings,
            self.columns.as_slice().iter().map(|slot| {
                let column = slot.as_ref().expect("initialized RNTuple column");
                (
                    column.first_element,
                    &column.pages.as_slice()[..column.page_count],
                )
            }),
        )
        .map_err(|cause| Error::io("writing RNTuple page list", start, 0, cause))?;
        self.groups.as_mut_slice()[self.group_count] = Group {
            first_entry: self.cluster_start,
            entries,
            page_list,
        };
        self.group_count += 1;
        self.cluster_start = self.entries;
        for column in self.columns.as_mut_slice().iter_mut().flatten() {
            column.first_element += column.cluster_elements;
            column.cluster_elements = 0;
            column.page_count = 0;
            column.index_end = 0;
            if let Some(indexes) = &mut column.switch_indexes {
                indexes.as_mut_slice().fill(0);
            }
        }
        Ok(())
    }
}

impl ColumnOutput {
    fn append_flat_bytes<W: Write + Seek>(
        &mut self,
        output: &mut Encoder<'_, Output<W>>,
        compression: &mut PageCompression,
        data: &mut Self,
        body: &[u8],
    ) -> Result<(), Error> {
        data.append_bytes(output, compression, body)?;
        let from = self.pending_elements * 8;
        self.pending.as_mut_slice()[from..from + 8]
            .copy_from_slice(&data.cluster_elements.to_le_bytes());
        self.pending_elements += 1;
        self.cluster_elements += 1;
        Ok(())
    }

    fn append_bytes<W: Write + Seek>(
        &mut self,
        output: &mut Encoder<'_, Output<W>>,
        compression: &mut PageCompression,
        mut value: &[u8],
    ) -> Result<(), Error> {
        while !value.is_empty() {
            let take = value.len().min(self.limit - self.pending_elements);
            let end = self.pending_elements + take;
            self.pending.as_mut_slice()[self.pending_elements..end].copy_from_slice(&value[..take]);
            self.pending_elements = end;
            self.cluster_elements += take as u64;
            value = &value[take..];
            if end == self.limit {
                self.seal(output, compression)?;
            }
        }
        Ok(())
    }

    fn seal<W: Write + Seek>(
        &mut self,
        output: &mut Encoder<'_, Output<W>>,
        compression: &mut PageCompression,
    ) -> Result<(), Error> {
        let elements = self.pending_elements;
        if elements == 0 {
            return Ok(());
        }
        let bits = self.encoding.bits();
        let size = crate::rntuple::native::packed_bytes(bits, elements as u64) as usize;
        let start = output.pos;
        let payload = &mut self.pending.as_mut_slice()[..size];
        if bits == 1 && !elements.is_multiple_of(8) {
            payload[size - 1] &= (1 << (elements % 8)) - 1;
        }
        let stored = match &mut compression.encoder {
            Some(encoder) => encoder.encode_rntuple(payload, start, output.sink.cancellation())?,
            None => payload,
        };
        let offset = wire::page(output, stored, size).map_err(|cause| {
            Error::io(
                "writing RNTuple page",
                start,
                (stored.len() + PAGE_CHECKSUM) as u64,
                cause,
            )
        })?;
        self.pages.as_mut_slice()[self.page_count] = PageLocation {
            elements: elements as u32,
            stored_bytes: stored.len() as u32,
            offset,
        };
        self.pending_elements = 0;
        self.page_count += 1;
        Ok(())
    }
}

struct StringPlan {
    remaining_bytes: u128,
    pages: u128,
    maximum: u128,
}

fn plan_byte_values(
    column: &ColumnOutput,
    mut lengths: impl ExactSizeIterator<Item = usize>,
    open_rows: usize,
    cluster_entries: usize,
) -> StringPlan {
    let mut plan = StringPlan {
        remaining_bytes: column.pending_elements as u128,
        pages: 0,
        maximum: 0,
    };
    let mut existing = u128::from(column.cluster_elements);
    let mut available = cluster_entries - open_rows;
    while lengths.len() != 0 {
        let take = lengths.len().min(available);
        let added: u128 = lengths
            .by_ref()
            .take(take)
            .map(|length| length as u128)
            .sum();
        let pages = (existing + added).div_ceil(column.limit as u128);
        plan.pages += pages;
        plan.maximum = plan.maximum.max(pages);
        plan.remaining_bytes += added;
        existing = 0;
        available = cluster_entries;
    }
    plan
}

fn with_encode_entry(mut error: Error, entry: u64) -> Error {
    if let Some(context) = error.encode_context_mut() {
        context.entries = Some(entry..entry.saturating_add(1));
    }
    error
}

fn invalid(context: &'static str) -> Error {
    Error::codec(ErrorKind::InvalidRequest, context)
}

fn encodings(shape: Shape) -> [Option<Encoding>; 2] {
    match shape {
        Shape::Primitive(primitive) | Shape::FixedArray(primitive) => {
            [Some(Encoding::Native(Native::of(primitive))), None]
        }
        Shape::Bytes => [Some(Encoding::Index), Some(Encoding::Bytes(CHAR_COLUMN))],
        Shape::Record => [None, None],
        Shape::Sequence | Shape::Optional => [Some(Encoding::Index), None],
        Shape::Variant => [Some(Encoding::Switch), None],
    }
}

fn physical_column(id: usize, field: u32, encoding: Encoding) -> RNTuplePhysicalColumn {
    RNTuplePhysicalColumn {
        id: RNTupleColumnId(id as u32),
        field: RNTupleFieldId(field),
        type_code: encoding.code(),
        bits_on_storage: encoding.bits(),
        representation_index: 0,
    }
}

fn prepare_columns<'t>(
    fields: impl ExactSizeIterator<Item = RNTupleWriteField<'t>> + Clone,
    budget: &MemoryBudget,
    page_entries: usize,
    cluster_entries: usize,
    composite: bool,
) -> Result<ColumnStorage, Error> {
    let pages_per_cluster = cluster_entries.div_ceil(page_entries);
    let mut column_count = 0usize;
    composites::visit_targets(fields.clone(), |field| {
        column_count += field.encodings().into_iter().flatten().count();
        Ok::<_, Error>(())
    })?;
    let column_list = (wire::COLUMN_RANGE as u128
        + pages_per_cluster as u128 * wire::PAGE_LOCATION_SIZE as u128)
        * column_count as u128;
    if column_list + wire::page_list_size(0, 0) as u128 > wire::MAX_BLOB as u128 {
        return Err(invalid("RNTuple page locations exceed one blob"));
    }
    let mut names = BudgetArray::filled(budget, fields.len(), b"".as_slice(), 0)?;
    for (name, field) in names.as_mut_slice().iter_mut().zip(fields.clone()) {
        *name = field.name();
    }
    names.as_mut_slice().sort_unstable();
    if names.as_slice().windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(invalid("duplicate RNTuple field name"));
    }
    drop(names);

    let mut columns = BudgetArray::empty_slots(budget, column_count)?;
    let mut slots = columns.as_mut_slice().iter_mut();
    composites::visit_targets(fields, |target| {
        let bad = || invalid("invalid RNTuple fixed array or page extent");
        let elements_per_entry = target
            .field
            .dimensions()
            .iter()
            .try_fold(1usize, |product, &extent| {
                if extent == 0 {
                    None
                } else {
                    product.checked_mul(extent)
                }
            })
            .ok_or_else(bad)?;
        for encoding in target.encodings().into_iter().flatten() {
            let (limit, pages) = match encoding {
                Encoding::Bytes(_) => (page_entries.checked_mul(8), 0),
                _ => (
                    page_entries.checked_mul(elements_per_entry),
                    pages_per_cluster,
                ),
            };
            let pages = if composite { 0 } else { pages };
            let limit = limit
                .filter(|&size| size <= i32::MAX as usize)
                .ok_or_else(bad)?;
            let bytes = crate::rntuple::native::packed_bytes(encoding.bits(), limit as u64);
            let width = match encoding {
                Encoding::Native(native) => native.primitive.width(),
                _ => 1,
            };
            if bytes + PAGE_CHECKSUM as u64 > wire::MAX_BLOB as u64
                || elements_per_entry.checked_mul(width).is_none()
            {
                return Err(bad());
            }
            *slots.next().unwrap() = Some(ColumnOutput {
                field: target.id,
                encoding,
                elements_per_entry,
                limit,
                pending: budget.allocate_buffer(bytes as usize)?,
                pending_elements: 0,
                pages: BudgetArray::filled(budget, pages, PageLocation::default(), 0)?,
                page_count: 0,
                cluster_elements: 0,
                first_element: 0,
                index_end: 0,
                switch_indexes: if let RNTupleWriteField::Variant { alternatives, .. } =
                    target.field
                {
                    Some(BudgetArray::filled(budget, alternatives.len(), 0u64, 0)?)
                } else {
                    None
                },
            });
        }
        Ok(())
    })?;
    Ok(columns)
}

fn open_failure<W>(destination: Output<W>, error: Error, stage: WriteStage) -> WriteFailure<W> {
    let progress = WriteProgress {
        stage,
        accepted_entries: 0,
        extent: None,
    };
    WriteFailure {
        destination: destination.into_inner(),
        error: error.into(),
        progress,
    }
}
