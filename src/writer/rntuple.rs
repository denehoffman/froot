//! Fixed-schema native RNTuple output in an ordinary ROOT file.
mod wire;

use super::{
    Aborted, Durability, Finished, WriteError, WriteFailure, WriteProgress, WriteStage,
    WriterState, check_empty, check_supplied_durability,
    compressed::{self, KeyBody, KeyRecord},
    encode::{self, Encoder},
    metadata,
    output::Output,
};
use crate::{
    Accounting, BudgetBuffer, CancellationToken, Error, ErrorKind, FieldValues, MemoryBudget,
    PrimitiveSlice, PrimitiveType, RNTupleColumnId, RNTupleFieldId, RNTuplePhysicalColumn,
    ReadOptions, Reservation, Schema, Shape, resources::BudgetArray, rntuple::native::Native,
};
use std::{
    io::{self, Seek, Write},
    rc::Rc,
};
use wire::{Blob, Group, PageLocation};

const PAGE_CHECKSUM: usize = size_of::<u64>();
const CLASS: &[u8] = b"ROOT::RNTuple";
const INFO_CLASS: &[u8] = b"TList";
const INFO_NAME: &[u8] = b"StreamerInfo";
const INFO_TITLE: &[u8] = b"Doubly linked list";
type FileSync<W> = fn(&mut W) -> io::Result<()>;

/// Explicit owner budget and entry targets for native pages and clusters.
pub struct RNTupleWriteOptions {
    memory: ReadOptions,
    page_entries: usize,
    cluster_entries: usize,
    durability: Durability,
    cancellation: Option<CancellationToken>,
}

impl RNTupleWriteOptions {
    pub fn new(budget: u64, page_entries: usize, cluster_entries: usize) -> Result<Self, Error> {
        if budget == 0
            || page_entries == 0
            || !(page_entries..=i32::MAX as usize).contains(&cluster_entries)
            || cluster_entries.div_ceil(page_entries)
                > (wire::MAX_BLOB - wire::page_list_size(1, 0)) / wire::PAGE_LOCATION_SIZE
        {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "invalid RNTuple writer budget or page and cluster targets",
            ));
        }
        Ok(Self {
            memory: ReadOptions::with_budget(budget)?,
            page_entries,
            cluster_entries,
            durability: Durability::Flushed,
            cancellation: None,
        })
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

struct ColumnOutput {
    native: Native,
    elements_per_entry: usize,
    pending: BudgetBuffer,
    pages: BudgetArray<PageLocation>,
}

/// A supplied destination with a fixed schema of native scalars or fixed arrays.
/// Finished output contains checksummed pages. Drop performs no output I/O.
pub struct RNTupleWriter<W> {
    destination: Output<W>,
    budget: MemoryBudget,
    schema: Schema,
    columns: BudgetArray<Option<ColumnOutput>>,
    groups: BudgetArray<Group>,
    header: Blob,
    header_checksum: u64,
    info_size: usize,
    page_entries: usize,
    cluster_entries: usize,
    pending_rows: usize,
    page_count: usize,
    group_count: usize,
    cluster_start: u64,
    entries: u64,
    extent: u64,
    stage: WriteStage,
    failure: Option<WriteError>,
    sync: Option<FileSync<W>>,
    _charge: Reservation,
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
        Self::open(destination, name, fields, options, None)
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
        Self::open(destination, name, fields, options, Some(sync))
    }

    fn open(
        destination: W,
        name: &[u8],
        fields: &[RNTupleFieldTarget<'_>],
        mut options: RNTupleWriteOptions,
        sync: Option<FileSync<W>>,
    ) -> Result<Self, WriteFailure<W>> {
        let mut destination = Output::new(destination, options.cancellation.take());
        let sync = sync.filter(|_| options.durability == Durability::FileSync);
        let open = (|| {
            check_supplied_durability(options.durability, sync.is_some())?;
            check_empty(&mut destination)?;
            let valid =
                |name: &[u8]| std::str::from_utf8(name).is_ok_and(crate::rntuple::valid_name);
            if name.len() > i16::MAX as usize
                || encode::key_bytes(CLASS, name, b"", false) > i16::MAX as usize
                || fields.is_empty()
                || !valid(name)
                || fields
                    .iter()
                    .any(|field| field.name.len() > wire::MAX_BLOB || !valid(field.name))
            {
                return Err(invalid("invalid RNTuple dataset or field names"));
            }
            let budget = crate::capacity::resolve(options.memory)?;
            let columns = prepare_columns(
                fields,
                &budget,
                options.page_entries,
                options.cluster_entries,
            )?;
            let layout = wire::header_layout(name, fields)
                .ok_or_else(|| invalid("RNTuple header exceeds one blob"))?;
            let schema = Schema::build_graph(
                &budget,
                name,
                &[],
                fields.iter().map(|field| {
                    (
                        field.name,
                        Some(field.shape()),
                        std::iter::empty(),
                        None,
                        field.dimensions.iter().copied(),
                        None,
                    )
                }),
                std::iter::once((0, fields.len())),
            )?;
            let groups = BudgetArray::filled(&budget, 0, Group::default(), 0)?;
            let charge = budget.reserve(
                (size_of::<Self>() - size_of::<W>()) as u64
                    + size_of::<xxhash_rust::xxh3::Xxh3>() as u64
                    + wire::ANCHOR_SIZE as u64,
            )?;
            let info_size = metadata::measure_classes(std::iter::empty())
                .map_err(|cause| Error::io("measuring RNTuple StreamerInfo", 0, 0, cause))?;
            if let Some(sync) = sync {
                destination.sync(
                    sync,
                    "checking supplied destination synchronization support",
                    0,
                )?;
            }
            Ok((budget, schema, columns, groups, charge, info_size, layout))
        })();
        let (budget, schema, columns, groups, charge, info_size, layout) = match open {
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
            .and_then(|()| wire::header(&mut output, name, fields, layout));
        let (header, header_checksum) = match opened {
            Ok(header) => header,
            Err(cause) => {
                let error = Error::io("writing RNTuple file header", output.pos, 0, cause);
                let stage = destination.bootstrap_stage(&error);
                return Err(open_failure(destination, error, stage));
            }
        };
        let extent = output.pos;
        let mut writer = Self {
            destination,
            budget,
            schema,
            columns,
            groups,
            header,
            header_checksum,
            info_size,
            page_entries: options.page_entries,
            cluster_entries: options.cluster_entries,
            pending_rows: 0,
            page_count: 0,
            group_count: 0,
            cluster_start: 0,
            entries: 0,
            extent,
            stage: WriteStage::Incomplete,
            failure: None,
            sync,
            _charge: charge,
        };
        if let Err(error) = writer.check_open("completing RNTuple writer creation") {
            let progress = writer.progress(true);
            return Err(WriteFailure {
                destination: writer.destination.into_inner(),
                error,
                progress,
            });
        }
        Ok(writer)
    }

    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    /// Inspect the fixed physical encoding and leaf field ID of each declared field.
    pub fn physical_columns(&self) -> impl ExactSizeIterator<Item = RNTuplePhysicalColumn> {
        physical_columns(self.schema.fields().map(|field| {
            let kind = match field.shape() {
                Some(Shape::Primitive(kind) | Shape::FixedArray(kind)) => kind,
                _ => unreachable!("validated fixed RNTuple schema"),
            };
            (
                Native::of(kind),
                field.dimensions().map_or(0, <[usize]>::len),
            )
        }))
    }

    pub fn state(&self) -> WriterState {
        if self.failure.is_some() {
            WriterState::Failed
        } else {
            WriterState::Open
        }
    }

    pub fn entries(&self) -> u64 {
        self.entries
    }

    pub fn accounting(&self) -> Accounting {
        self.budget.snapshot()
    }

    pub fn memory_budget(&self) -> MemoryBudget {
        self.budget.clone()
    }

    fn progress(&self, failed: bool) -> WriteProgress {
        WriteProgress {
            stage: self.stage,
            accepted_entries: self.entries,
            extent: (!(failed && self.stage == WriteStage::Incomplete)).then_some(self.extent),
        }
    }

    fn wrap(&self, error: Error, failed: bool) -> WriteError {
        WriteError {
            error: Rc::new(error),
            schema: Some(self.schema.clone()),
            progress: Some(self.progress(failed)),
        }
    }

    fn fail(&mut self, error: Error) -> WriteError {
        if error.kind == ErrorKind::Cancelled {
            self.columns.release();
            self.groups.release();
        }
        let error = self.wrap(error, true);
        self.failure = Some(error.clone());
        error
    }

    fn check_open(&mut self, context: &'static str) -> Result<(), WriteError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        self.destination
            .check(context, self.extent)
            .map_err(|error| self.fail(error))
    }

    fn admit_append(&mut self, count: usize) -> Result<(), Error> {
        let file_limit = |context| Error::new(ErrorKind::Unsupported, context, self.extent, 0);
        let eventual_cluster_rows = u128::from(self.entries - self.cluster_start) + count as u128;
        let cluster_target = self.cluster_entries as u128;
        let page_target = self.page_entries as u128;
        let clusters = eventual_cluster_rows.div_ceil(cluster_target);
        let planned_pages = (eventual_cluster_rows / cluster_target)
            * cluster_target.div_ceil(page_target)
            + (eventual_cluster_rows % cluster_target).div_ceil(page_target);
        let new_pages = planned_pages - self.page_count as u128;
        let columns = self.columns.as_slice().len();
        let page_bytes: u128 = self
            .columns
            .as_slice()
            .iter()
            .flatten()
            .map(|column| {
                let packed = |rows: u128| {
                    (rows * column.elements_per_entry as u128 * u128::from(column.native.bits))
                        .div_ceil(8)
                };
                let cluster_bytes = |rows: u128| {
                    (rows / page_target) * packed(page_target) + packed(rows % page_target)
                };
                let remaining = (eventual_cluster_rows / cluster_target)
                    * cluster_bytes(cluster_target)
                    + cluster_bytes(eventual_cluster_rows % cluster_target)
                    - self.page_count as u128 * packed(page_target);
                new_pages * (wire::BLOB_KEY + PAGE_CHECKSUM) as u128 + remaining
            })
            .sum();
        let page_lists = clusters * (wire::BLOB_KEY + wire::page_list_size(columns, 0)) as u128
            + planned_pages * wire::PAGE_LOCATION_SIZE as u128 * columns as u128;
        let total_groups = self.group_count as u128 + clusters;
        let footer_bytes = wire::footer_size(0) as u128 + total_groups * wire::GROUP_SIZE as u128;
        let anchor_key = encode::key_bytes(CLASS, self.schema.dataset_name(), b"", false);
        let container_key = encode::key_bytes(b"TFile", encode::FILE_NAME, b"", false);
        let finish = 2 * anchor_key
            + wire::ANCHOR_SIZE
            + encode::key_bytes(INFO_CLASS, INFO_NAME, INFO_TITLE, false)
            + self.info_size
            + 2 * container_key
            + 4
            + 10;
        let end = u128::from(self.extent)
            + page_bytes
            + page_lists
            + footer_bytes
            + wire::BLOB_KEY as u128
            + finish as u128;
        if end >= u128::from(encode::SMALL_FILE_LIMIT) || footer_bytes > wire::MAX_BLOB as u128 {
            return Err(file_limit(
                "RNTuple output exceeds the supported small-file or footer extent",
            ));
        }
        let need = total_groups as usize;
        let capacity = self.groups.as_slice().len();
        if need > capacity {
            let grow = need.max(capacity.saturating_mul(2));
            let allocate = |capacity| {
                BudgetArray::filled(&self.budget, capacity, Group::default(), self.extent)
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

    /// Synchronously accept values from a single declared i32 scalar field.
    pub fn append(&mut self, values: &[i32]) -> Result<(), WriteError> {
        self.append_fields(&[FieldValues::Scalar(PrimitiveSlice::I32(values))])
    }

    /// Append equal-length logical columns in declaration order. Arrays supply
    /// the declared axes and flat values in outer-to-inner row order.
    pub fn append_fields(&mut self, input: &[FieldValues<'_>]) -> Result<(), WriteError> {
        self.check_open("appending RNTuple entries")?;
        let rows = self
            .input_rows(input)
            .map_err(|error| self.wrap(error, false))?;
        self.admit_append(rows)
            .map_err(|error| self.wrap(error, false))?;
        self.append_admitted(input, rows)
            .map_err(|error| self.fail(error))?;
        self.check_open("completing RNTuple append")
    }

    fn input_rows(&self, input: &[FieldValues<'_>]) -> Result<usize, Error> {
        if input.len() != self.columns.as_slice().len() {
            return Err(invalid("RNTuple append requires every declared field"));
        }
        let mut rows = None;
        for ((field, column), &input_value) in self
            .schema
            .fields()
            .zip(self.columns.as_slice().iter().flatten())
            .zip(input)
        {
            let (dimensions, values) = input_value.parts();
            let current = values.len() / column.elements_per_entry;
            if values.kind() != column.native.primitive
                || dimensions != field.dimensions().unwrap_or(&[])
                || matches!(field.shape(), Some(Shape::Primitive(_)))
                    != matches!(input_value, FieldValues::Scalar(_))
                || !values.len().is_multiple_of(column.elements_per_entry)
                || rows.is_some_and(|rows| rows != current)
            {
                return Err(invalid(
                    "RNTuple input shape, primitive or row count differs from its declaration",
                ));
            }
            rows = Some(current);
        }
        Ok(rows.expect("nonempty fixed RNTuple schema"))
    }

    fn append_admitted(&mut self, input: &[FieldValues<'_>], rows: usize) -> Result<(), Error> {
        let mut consumed = 0;
        while consumed < rows {
            self.destination
                .check("encoding RNTuple pages", self.extent)?;
            let cluster_rows = (self.entries - self.cluster_start) as usize;
            let take = (rows - consumed)
                .min(self.page_entries - self.pending_rows)
                .min(self.cluster_entries - cluster_rows);
            for (column, values) in self.columns.as_mut_slice().iter_mut().flatten().zip(input) {
                let per_row = column.elements_per_entry;
                let values = values
                    .parts()
                    .1
                    .range(consumed * per_row..(consumed + take) * per_row);
                column.native.pack(
                    column.pending.as_mut_slice(),
                    self.pending_rows * per_row,
                    values,
                );
            }
            self.pending_rows += take;
            self.entries += take as u64;
            consumed += take;
            if cluster_rows + take == self.cluster_entries {
                self.seal_cluster()?;
            } else if self.pending_rows == self.page_entries {
                self.seal_pages()?;
            }
        }
        Ok(())
    }

    fn seal_pages(&mut self) -> Result<(), Error> {
        if self.pending_rows == 0 {
            return Ok(());
        }
        let mut output = Encoder {
            sink: &mut self.destination,
            pos: self.extent,
            base: self.extent,
        };
        for column in self.columns.as_mut_slice().iter_mut().flatten() {
            let elements = self.pending_rows * column.elements_per_entry;
            let size = column.native.packed_bytes(elements as u64) as usize;
            let start = output.pos;
            let payload = &mut column.pending.as_mut_slice()[..size + PAGE_CHECKSUM];
            if column.native.bits == 1 && !elements.is_multiple_of(8) {
                payload[size - 1] &= (1 << (elements % 8)) - 1;
            }
            let offset = wire::page(&mut output, payload).map_err(|cause| {
                Error::io("writing RNTuple page", start, payload.len() as u64, cause)
            })?;
            column.pages.as_mut_slice()[self.page_count] = PageLocation {
                elements: elements as u32,
                offset,
            };
        }
        self.pending_rows = 0;
        self.page_count += 1;
        self.extent = output.pos;
        Ok(())
    }

    fn seal_cluster(&mut self) -> Result<(), Error> {
        let entries = self.entries - self.cluster_start;
        if entries == 0 {
            return Ok(());
        }
        self.seal_pages()?;
        let start = self.extent;
        let mut output = Encoder {
            sink: &mut self.destination,
            pos: start,
            base: start,
        };
        let page_list = wire::page_list(
            &mut output,
            self.header_checksum,
            self.cluster_start,
            entries,
            self.page_count,
            self.columns.as_slice().iter().map(|slot| {
                let column = slot.as_ref().expect("initialized RNTuple column");
                (
                    self.cluster_start * column.elements_per_entry as u64,
                    column.native,
                    &column.pages.as_slice()[..self.page_count],
                )
            }),
        )
        .map_err(|cause| Error::io("writing RNTuple page list", start, 0, cause))?;
        self.groups.as_mut_slice()[self.group_count] = Group {
            first_entry: self.cluster_start,
            entries,
            page_list,
        };
        self.extent = output.pos;
        self.group_count += 1;
        self.page_count = 0;
        self.cluster_start = self.entries;
        Ok(())
    }

    fn flush_destination(&mut self) -> Result<(), WriteError> {
        self.destination.flush().map_err(|cause| {
            self.fail(Error::io(
                "flushing RNTuple destination",
                self.extent,
                0,
                cause,
            ))
        })
    }

    /// Seal pending pages and their cluster group, and flush the supplied sink.
    /// Readback requires a successful `finish`.
    pub fn flush(&mut self) -> Result<(), WriteError> {
        self.check_open("flushing RNTuple writer")?;
        self.seal_cluster().map_err(|error| self.fail(error))?;
        self.flush_destination()?;
        self.check_open("completing RNTuple flush")
    }

    fn finalize(&mut self) -> Result<(), Error> {
        self.seal_cluster()?;
        let start = self.extent;
        let mut output = Encoder {
            sink: &mut self.destination,
            pos: start,
            base: start,
        };
        let footer = wire::footer(
            &mut output,
            self.header_checksum,
            &self.groups.as_slice()[..self.group_count],
        )
        .map_err(|cause| Error::io("writing RNTuple footer", start, 0, cause))?;
        let anchor = wire::anchor(self.header, footer);
        let key = KeyRecord {
            class: CLASS,
            name: self.schema.dataset_name(),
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
        self.extent = compressed::finalize(output.sink, output.pos, &key, &catalogue, None, 0)?;
        self.stage = WriteStage::Finalized;
        Ok(())
    }

    fn complete(&mut self) -> Result<(), WriteError> {
        self.check_open("finishing RNTuple output")?;
        self.finalize().map_err(|error| self.fail(error))?;
        self.flush_destination()?;
        self.stage = WriteStage::Flushed;
        if let Some(sync) = self.sync {
            self.destination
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
        let destination = self.destination.into_inner();
        match result {
            Ok(()) => Ok(Finished {
                destination,
                entries: self.entries,
                extent: self.extent,
                progress,
                schema: self.schema,
                file_version: 64004,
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
        let destination = self.destination.into_inner();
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

fn invalid(context: &'static str) -> Error {
    Error::codec(ErrorKind::InvalidRequest, context)
}

fn physical_columns(
    fields: impl ExactSizeIterator<Item = (Native, usize)>,
) -> impl ExactSizeIterator<Item = RNTuplePhysicalColumn> {
    let mut field = 0u32;
    fields.enumerate().map(move |(id, (native, depth))| {
        let leaf = field + depth as u32;
        field = leaf + 1;
        RNTuplePhysicalColumn {
            id: RNTupleColumnId(id as u32),
            field: RNTupleFieldId(leaf),
            type_code: native.code,
            bits_on_storage: native.bits,
            representation_index: 0,
        }
    })
}

fn prepare_columns(
    fields: &[RNTupleFieldTarget<'_>],
    budget: &MemoryBudget,
    page_entries: usize,
    cluster_entries: usize,
) -> Result<BudgetArray<Option<ColumnOutput>>, Error> {
    let pages_per_cluster = cluster_entries.div_ceil(page_entries);
    let column_list = (wire::COLUMN_RANGE as u128
        + pages_per_cluster as u128 * wire::PAGE_LOCATION_SIZE as u128)
        * fields.len() as u128;
    if column_list + wire::page_list_size(0, 0) as u128 > wire::MAX_BLOB as u128 {
        return Err(invalid("RNTuple page locations exceed one blob"));
    }
    let mut names = BudgetArray::filled(budget, fields.len(), b"".as_slice(), 0)?;
    for (name, field) in names.as_mut_slice().iter_mut().zip(fields) {
        *name = field.name;
    }
    names.as_mut_slice().sort_unstable();
    if names.as_slice().windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(invalid("duplicate RNTuple field name"));
    }
    drop(names);

    let mut columns = BudgetArray::empty_slots(budget, fields.len())?;
    for (slot, field) in columns.as_mut_slice().iter_mut().zip(fields) {
        let native = Native::of(field.primitive);
        let bad = || invalid("invalid RNTuple fixed array or page extent");
        let elements_per_entry = field
            .dimensions
            .iter()
            .try_fold(1usize, |product, &extent| {
                if extent == 0 {
                    None
                } else {
                    product.checked_mul(extent)
                }
            })
            .ok_or_else(bad)?;
        let page_elements = page_entries
            .checked_mul(elements_per_entry)
            .filter(|&size| size <= i32::MAX as usize)
            .ok_or_else(bad)?;
        let bytes = native.packed_bytes(page_elements as u64) + PAGE_CHECKSUM as u64;
        if bytes > wire::MAX_BLOB as u64
            || elements_per_entry
                .checked_mul(native.primitive.width())
                .is_none()
        {
            return Err(bad());
        }
        *slot = Some(ColumnOutput {
            native,
            elements_per_entry,
            pending: budget.allocate_buffer(bytes as usize)?,
            pages: BudgetArray::filled(budget, pages_per_cluster, PageLocation::default(), 0)?,
        });
    }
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
