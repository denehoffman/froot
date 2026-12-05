//! Fixed-schema native i32 RNTuple output in an ordinary ROOT file.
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
    Accounting, BudgetBuffer, CancellationToken, Error, ErrorKind, MemoryBudget, PrimitiveType,
    ReadOptions, Reservation, Schema, Shape, resources::BudgetArray,
};
use std::{
    io::{self, Seek, Write},
    rc::Rc,
};
use wire::{Blob, Group, PageLocation};

const WIDTH: usize = size_of::<i32>();
const PAGE_CHECKSUM: usize = size_of::<u64>();
const CLASS: &[u8] = b"ROOT::RNTuple";
const INFO_CLASS: &[u8] = b"TList";
const INFO_NAME: &[u8] = b"StreamerInfo";
const INFO_TITLE: &[u8] = b"Doubly linked list";
type FileSync<W> = fn(&mut W) -> io::Result<()>;

/// Explicit owner budget and entry targets for raw native i32 pages and clusters.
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
            || !(1..=(wire::MAX_BLOB - PAGE_CHECKSUM) / WIDTH).contains(&page_entries)
            || !(page_entries..=i32::MAX as usize).contains(&cluster_entries)
            || cluster_entries.div_ceil(page_entries)
                > (wire::MAX_BLOB - wire::page_list_size(0)) / wire::PAGE_LOCATION_SIZE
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

/// A supplied destination with one fixed, top-level native i32 field.
/// Finished output contains checksummed pages. Drop performs no output I/O.
pub struct RNTupleWriter<W> {
    destination: Output<W>,
    budget: MemoryBudget,
    schema: Schema,
    pending: BudgetBuffer,
    pages: BudgetArray<PageLocation>,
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
        Self::open(destination, name, field, options, None)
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
        Self::open(destination, name, field, options, Some(sync))
    }

    fn open(
        destination: W,
        name: &[u8],
        field: &[u8],
        mut options: RNTupleWriteOptions,
        sync: Option<FileSync<W>>,
    ) -> Result<Self, WriteFailure<W>> {
        let mut destination = Output::new(destination, options.cancellation.take());
        let sync = sync.filter(|_| options.durability == Durability::FileSync);
        let open = (|| {
            check_supplied_durability(options.durability, sync.is_some())?;
            check_empty(&mut destination)?;
            if name.len() > i16::MAX as usize
                || field.len() > wire::MAX_BLOB
                || encode::key_bytes(CLASS, name, b"", false) > i16::MAX as usize
                || wire::header_size(name, field) > wire::MAX_BLOB
                || ![name, field]
                    .iter()
                    .all(|bytes| std::str::from_utf8(bytes).is_ok_and(crate::rntuple::valid_name))
            {
                return Err(Error::codec(
                    ErrorKind::InvalidRequest,
                    "invalid RNTuple dataset or field name",
                ));
            }
            let budget = crate::capacity::resolve(options.memory)?;
            let schema = Schema::build(
                &budget,
                name,
                &[],
                std::iter::once((
                    field,
                    Some(Shape::Primitive(PrimitiveType::I32)),
                    std::iter::empty(),
                )),
            )?;
            let pending = budget.allocate_buffer(options.page_entries * WIDTH + PAGE_CHECKSUM)?;
            let pages = BudgetArray::filled(
                &budget,
                options.cluster_entries.div_ceil(options.page_entries),
                PageLocation::default(),
                0,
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
            Ok((budget, schema, pending, pages, groups, charge, info_size))
        })();
        let (budget, schema, pending, pages, groups, charge, info_size) = match open {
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
            .and_then(|()| wire::header(&mut output, name, field));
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
            pending,
            pages,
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
            self.pending.release();
            self.pages.release();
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
        let page_bytes = new_pages * (wire::BLOB_KEY + PAGE_CHECKSUM) as u128
            + (count as u128 + self.pending_rows as u128) * WIDTH as u128;
        let page_lists = clusters * (wire::BLOB_KEY + wire::page_list_size(0)) as u128
            + planned_pages * wire::PAGE_LOCATION_SIZE as u128;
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

    /// Synchronously accept values from the declared i32 field.
    pub fn append(&mut self, values: &[i32]) -> Result<(), WriteError> {
        self.check_open("appending RNTuple entries")?;
        self.admit_append(values.len())
            .map_err(|error| self.wrap(error, false))?;
        self.append_admitted(values)
            .map_err(|error| self.fail(error))?;
        self.check_open("completing RNTuple append")
    }

    fn append_admitted(&mut self, mut values: &[i32]) -> Result<(), Error> {
        while !values.is_empty() {
            self.destination
                .check("encoding RNTuple page", self.extent)?;
            let cluster_rows = (self.entries - self.cluster_start) as usize;
            let take = values
                .len()
                .min(self.page_entries - self.pending_rows)
                .min(self.cluster_entries - cluster_rows);
            let bytes = &mut self.pending.as_mut_slice()
                [self.pending_rows * WIDTH..(self.pending_rows + take) * WIDTH];
            let (slots, remainder) = bytes.as_chunks_mut::<WIDTH>();
            debug_assert!(remainder.is_empty());
            for (slot, value) in slots.iter_mut().zip(&values[..take]) {
                *slot = value.to_le_bytes();
            }
            self.pending_rows += take;
            self.entries += take as u64;
            values = &values[take..];
            if cluster_rows + take == self.cluster_entries {
                self.seal_cluster()?;
            } else if self.pending_rows == self.page_entries {
                self.seal_page()?;
            }
        }
        Ok(())
    }

    fn seal_page(&mut self) -> Result<(), Error> {
        if self.pending_rows == 0 {
            return Ok(());
        }
        let start = self.extent;
        let mut output = Encoder {
            sink: &mut self.destination,
            pos: start,
            base: start,
        };
        let sealed = self.pending_rows * WIDTH + PAGE_CHECKSUM;
        let offset = wire::page(&mut output, &mut self.pending.as_mut_slice()[..sealed])
            .map_err(|cause| Error::io("writing RNTuple page", start, sealed as u64, cause))?;
        self.pages.as_mut_slice()[self.page_count] = PageLocation {
            elements: self.pending_rows as u32,
            offset,
        };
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
        self.seal_page()?;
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
            &self.pages.as_slice()[..self.page_count],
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
