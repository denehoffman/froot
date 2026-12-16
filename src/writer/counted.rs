use super::compressed::{self, CompressedOutput, KeyBody, KeyRecord};
use super::encode::{self, BasketIndex, CounterReference, Encoder, LeafSpec, Names};
use super::metadata::Profile;
use super::user_info::{Snapshot, SnapshotInput, UserInfoBuilder};
use super::{
    Aborted, Finished, WriteError, WriteFailure, WriteOptions, WriteProgress, WriteStage,
    WriterState, open_compression, output::Output,
};
use crate::resources::BudgetArray;
use crate::ttree::TreeClass;
use crate::{
    Accounting, BudgetBuffer, EncoderRegistry, Error, ErrorKind, MemoryBudget, PrimitiveSlice,
    PrimitiveType, Reservation, Schema, Shape, UserInfo,
};
use std::cell::Cell;
use std::io::{self, Seek, SeekFrom, Write};
use std::rc::Rc;

mod object;
pub(super) mod skim;

const BASKET_CAPACITY: &str = "counted basket exceeds ROOT record width";

/// A primitive branch whose outer sequence length comes from the shared
/// signed i32 counter supplied to the writer. Each branch has its own basket target.
#[derive(Clone, Copy, Debug)]
pub struct CountedBranch<'a> {
    pub name: &'a [u8],
    pub primitive: PrimitiveType,
    pub inner_dimensions: &'a [usize],
    pub basket_entries: usize,
}

/// The input column for a counted branch. Offsets index logical sequence
/// elements, and native values include all scalars in each fixed inner array.
#[derive(Clone, Copy, Debug)]
pub struct CountedValues<'a> {
    pub offsets: &'a [usize],
    pub inner_dimensions: &'a [usize],
    pub values: PrimitiveSlice<'a>,
}

/// The stored layout of one branch in a TTree declared from scratch.
#[derive(Clone, Copy, Debug)]
pub enum TreeBranchTarget<'a> {
    Scalar(PrimitiveType),
    /// An unsplit physics object with a matching record column.
    Object(crate::TreeObject),
    Counted {
        /// Declaration index of the preceding i32 or u32 scalar counter.
        counter: usize,
        primitive: PrimitiveType,
        inner_dimensions: &'a [usize],
    },
}

/// Borrowed batch values for one declared branch.
#[derive(Clone, Copy, Debug)]
pub enum TreeBranchValues<'a> {
    Scalar(PrimitiveSlice<'a>),
    /// Native records for the declared physics object.
    Object(crate::RecordColumns<'a>),
    Counted(CountedValues<'a>),
}

impl<'a> From<PrimitiveSlice<'a>> for TreeBranchValues<'a> {
    fn from(values: PrimitiveSlice<'a>) -> Self {
        Self::Scalar(values)
    }
}

impl<'a> From<crate::PrimitiveSequenceColumns<'a>> for CountedValues<'a> {
    fn from(column: crate::PrimitiveSequenceColumns<'a>) -> Self {
        Self {
            offsets: column.offsets(),
            inner_dimensions: column.inner_dimensions(),
            values: column.values(),
        }
    }
}

enum Payload {
    Primitive(PrimitiveType),
    Vector(crate::vector::VectorProfile),
    Object(object::Plan),
}

impl Payload {
    fn object(&self) -> Option<&object::Plan> {
        match self {
            Self::Object(plan) => Some(plan),
            Self::Primitive(_) | Self::Vector(_) => None,
        }
    }

    fn stride(&self) -> usize {
        match self {
            Self::Primitive(kind) => kind.width(),
            // Objects and vectors reserve the full framed byte length.
            Self::Object(_) | Self::Vector(_) => 1,
        }
    }

    fn names<'a>(
        &self,
        title: &'a [u8],
        name_len: usize,
        tree: &'a [u8],
        compression: u32,
    ) -> Names<'a> {
        let (leaf_title, layout) = match self {
            Self::Primitive(kind) => (title, encode::Layout::Scalar(*kind)),
            Self::Object(plan) => (plan.class(), encode::Layout::Object(plan.class())),
            Self::Vector(profile) => (profile.name, encode::Layout::Object(profile.name)),
        };
        Names {
            tree,
            field: &title[..name_len],
            leaf_title,
            layout,
            compression,
            user_info: None,
        }
    }
}

struct Branch {
    title: BudgetBuffer,
    name_len: usize,
    leaf_title_len: usize,
    payload: Payload,
    elements: usize,
    counter: Option<usize>,
    maximum: Option<u32>,
    target: usize,
    pending: BudgetBuffer,
    used: usize,
    rows: usize,
    offsets: BudgetArray<u32>,
    index: BudgetArray<BasketIndex>,
    baskets: usize,
    alias: Cell<u32>,
}

impl Branch {
    fn new(
        budget: &MemoryBudget,
        name: &[u8],
        payload: Payload,
        counter: Option<(&[u8], usize)>,
        dimensions: &[usize],
        target: usize,
    ) -> Result<Self, Error> {
        let reference = counter.map_or(&[][..], |(name, _)| name);
        let elements =
            crate::schema::array_elements(dimensions.iter().copied()).ok_or_else(overflow)?;
        if elements
            .checked_mul(payload.stride())
            .is_none_or(|width| width > i32::MAX as usize)
        {
            return Err(overflow());
        }
        let length = name
            .len()
            .checked_add(if counter.is_some() {
                reference.len() + 2
            } else {
                0
            })
            .and_then(|base| {
                dimensions.iter().try_fold(base, |total, len| {
                    total.checked_add(len.ilog10() as usize + 3)
                })
            })
            .filter(|&length| length < 0x3fff_ffff - 2)
            .ok_or_else(overflow)?;
        let suffix = match payload {
            Payload::Primitive(kind) => Some(kind.leaf().code),
            Payload::Object(_) | Payload::Vector(_) => None,
        };
        let mut title = budget.allocate_buffer(length + if suffix.is_some() { 2 } else { 0 })?;
        let raw = title.as_mut_slice();
        raw[..name.len()].copy_from_slice(name);
        if let Some(code) = suffix {
            raw[length..].copy_from_slice(&[b'/', code]);
        }
        let mut output = &mut raw[name.len()..length];
        if counter.is_some() {
            output.write_all(b"[").expect("measured counter title");
            output.write_all(reference).expect("measured counter title");
            output.write_all(b"]").expect("measured counter title");
        }
        for extent in dimensions {
            write!(output, "[{extent}]").expect("measured fixed dimensions");
        }
        Ok(Self {
            title,
            name_len: name.len(),
            leaf_title_len: length,
            payload,
            elements,
            counter: counter.map(|(_, index)| index),
            maximum: None,
            target,
            pending: budget.allocate_buffer(0)?,
            offsets: BudgetArray::filled(budget, 0, 0, 0)?,
            index: BudgetArray::filled(budget, 0, BasketIndex::default(), 0)?,
            used: 0,
            rows: 0,
            baskets: 0,
            alias: Cell::new(0),
        })
    }

    fn name(&self) -> &[u8] {
        &self.title.as_slice()[..self.name_len]
    }

    fn has_offsets(&self) -> bool {
        self.counter.is_some() || !matches!(self.payload, Payload::Primitive(_))
    }

    fn names<'a>(&'a self, tree: &'a [u8], compression: u32) -> Names<'a> {
        self.payload
            .names(self.title.as_slice(), self.name_len, tree, compression)
    }

    fn spec(&self) -> Option<LeafSpec<'_>> {
        let Payload::Primitive(kind) = self.payload else {
            return None;
        };
        let target = kind.leaf();
        Some(LeafSpec {
            name: self.name(),
            title: &self.title.as_slice()[..self.leaf_title_len],
            class: target.class.name(),
            elements: self.elements,
            width: kind.width(),
            offset: 0,
            unsigned: target.unsigned,
            object: false,
        })
    }

    fn index(&self) -> &[BasketIndex] {
        &self.index.as_slice()[..self.baskets]
    }

    fn pending_size(
        &self,
        counts: impl ExactSizeIterator<Item = i32>,
        limit: usize,
    ) -> Result<PendingSize, Error> {
        let target = self.target.min(limit);
        let pending_rows = self.rows.checked_add(counts.len()).ok_or_else(overflow)?;
        let flush_pending = self.rows >= target;
        let future = if flush_pending {
            1 + counts.len().div_ceil(target)
        } else {
            pending_rows.div_ceil(target)
        };
        let baskets = self
            .baskets
            .checked_add(future)
            .filter(|&count| count < 0x3fff_ffff / 20)
            .ok_or_else(overflow)?;
        let stride = self.elements * self.payload.stride();
        if !self.has_offsets() {
            // A smaller target may flush an existing, larger basket first.
            // Fixed-width branches need only the row count, even for counters.
            let largest = self.rows.max(pending_rows.min(target));
            return Ok(PendingSize {
                body: self.body_bytes(largest.saturating_mul(stride), largest)?,
                offsets: 0,
                baskets,
                future,
                payload_bytes: (pending_rows as u64)
                    .checked_mul(stride as u64)
                    .ok_or_else(overflow)?,
            });
        }

        let mut used = self.used;
        let mut rows = self.rows;
        let mut max_body = 0;
        let mut payload_bytes = used as u64;
        if flush_pending {
            max_body = self.body_bytes(used, rows)?;
            used = 0;
            rows = 0;
        }
        for count in counts {
            let length = stride.checked_mul(count as usize).ok_or_else(overflow)?;
            used = used.checked_add(length).ok_or_else(overflow)?;
            payload_bytes = payload_bytes
                .checked_add(length as u64)
                .ok_or_else(overflow)?;
            rows += 1;
            if rows == target {
                max_body = max_body.max(self.body_bytes(used, rows)?);
                rows = 0;
                used = 0;
            }
        }
        if rows != 0 {
            max_body = max_body.max(self.body_bytes(used, rows)?);
        }
        payload_bytes = payload_bytes
            .checked_add(4 * pending_rows as u64)
            .and_then(|bytes| bytes.checked_add(8 * future as u64))
            .ok_or_else(overflow)?;
        Ok(PendingSize {
            body: max_body,
            offsets: pending_rows.min(target),
            baskets,
            future,
            payload_bytes,
        })
    }

    fn body_bytes(&self, data: usize, rows: usize) -> Result<usize, Error> {
        let table = if self.has_offsets() {
            (rows + 2) * 4
        } else {
            0
        };
        data.checked_add(table)
            .filter(|&size| size <= i32::MAX as usize)
            .ok_or_else(|| Error::codec(ErrorKind::InvalidRequest, BASKET_CAPACITY))
    }

    fn reserve(
        &self,
        budget: &MemoryBudget,
        size: PendingSize,
        offset: u64,
    ) -> Result<Growth, Error> {
        let pending = if size.body > self.pending.len() {
            let mut pending = budget.allocate_buffer(size.body)?;
            pending.as_mut_slice()[..self.used]
                .copy_from_slice(&self.pending.as_slice()[..self.used]);
            Some(pending)
        } else {
            None
        };
        let index = if size.baskets > self.index.as_slice().len() {
            let mut index =
                BudgetArray::filled(budget, size.baskets, BasketIndex::default(), offset)?;
            index.as_mut_slice()[..self.baskets].copy_from_slice(self.index());
            Some(index)
        } else {
            None
        };
        let offsets = if size.offsets > self.offsets.as_slice().len() {
            let mut offsets = BudgetArray::filled(budget, size.offsets, 0, offset)?;
            offsets.as_mut_slice()[..self.rows]
                .copy_from_slice(&self.offsets.as_slice()[..self.rows]);
            Some(offsets)
        } else {
            None
        };
        Ok(Growth {
            pending,
            index,
            offsets,
        })
    }

    fn apply(&mut self, growth: Growth) {
        if let Some(pending) = growth.pending {
            self.pending = pending;
        }
        if let Some(index) = growth.index {
            self.index = index;
        }
        if let Some(offsets) = growth.offsets {
            self.offsets = offsets;
        }
    }

    fn append_values(&mut self, values: PrimitiveSlice<'_>) {
        let end = self.used + values.len() * self.payload.stride();
        values.write_be(&mut self.pending.as_mut_slice()[self.used..end]);
        self.used = end;
    }

    fn flush<W: Write + Seek>(
        &mut self,
        output: &mut Encoder<'_, Output<W>>,
        tree: &[u8],
        settings: u32,
        compression: Option<&mut CompressedOutput>,
        entries: u64,
    ) -> Result<(), Error> {
        if self.rows == 0 {
            return Ok(());
        }
        let offsets = self
            .has_offsets()
            .then(|| &self.offsets.as_slice()[..self.rows]);
        let names = self
            .payload
            .names(self.title.as_slice(), self.name_len, tree, settings);
        let mut index = compressed::write_basket(
            output,
            &names,
            compressed::BasketData {
                payload: self.pending.as_mut_slice(),
                used: self.used,
                rows: self.rows,
                offsets,
            },
            compression,
        )?;
        index.first = entries - self.rows as u64;
        self.index.as_mut_slice()[self.baskets] = index;
        self.baskets += 1;
        self.rows = 0;
        self.used = 0;
        Ok(())
    }
}

struct Growth {
    pending: Option<BudgetBuffer>,
    index: Option<BudgetArray<BasketIndex>>,
    offsets: Option<BudgetArray<u32>>,
}

#[derive(Clone, Copy)]
struct PendingSize {
    body: usize,
    offsets: usize,
    baskets: usize,
    future: usize,
    payload_bytes: u64,
}

fn overflow() -> Error {
    Error::codec(
        ErrorKind::InvalidRequest,
        "counted tree exceeds record or file extent limits",
    )
}

pub(super) struct TreeMetadata<'a> {
    class: TreeClass,
    tree: &'a [u8],
    branches: &'a [Option<Branch>],
    entries: u64,
    settings: u32,
    user_info: Option<&'a Snapshot>,
}

impl TreeMetadata<'_> {
    pub fn emit<W: Write + Seek>(&self, output: &mut Encoder<'_, W>) -> io::Result<()> {
        let (stored, decoded) = self
            .branches
            .iter()
            .flatten()
            .map(|branch| encode::index_sizes(branch.index()))
            .fold((0, 0), |(stored, decoded), (a, b)| {
                (stored + a, decoded + b)
            });
        let tuple = self
            .class
            .tuple()
            .map(|(class, _)| output.begin_frame(class.version as u16))
            .transpose()?;
        let tree = output.tree_header(self.tree, self.entries, stored, decoded)?;
        let branches = output.array(self.branches.len())?;
        for branch in self.branches.iter().flatten() {
            let reference = CounterReference {
                tag: branch.counter.map_or(0, |index| {
                    self.branches[index]
                        .as_ref()
                        .expect("declared counter")
                        .alias
                        .get()
                }),
                maximum: branch.maximum,
            };
            let at = output.tree_branch(
                &branch.names(self.tree, self.settings),
                branch.index(),
                self.entries,
                branch.spec(),
                reference,
            )?;
            let tag = (at - output.base + 2) as u32;
            branch.alias.set(tag);
        }
        output.end_frame(branches)?;
        let leaves = output.array(self.branches.len())?;
        for branch in self.branches.iter().flatten() {
            output.u32(branch.alias.get())?;
        }
        output.end_frame(leaves)?;
        output.tree_footer(tree, self.user_info)?;
        if let Some(frame) = tuple {
            output.u32(self.branches.len() as u32)?;
            output.end_frame(frame)?;
        }
        Ok(())
    }

    fn size(&self) -> Result<usize, Error> {
        let key = encode::key_bytes(self.class.name(), self.tree, b"", true) as u64;
        let mut counter = encode::Counter::default();
        counter.seek(SeekFrom::Start(key)).map_err(|_| overflow())?;
        let mut encoder = Encoder {
            sink: &mut counter,
            pos: key,
            base: 0,
        };
        self.emit(&mut encoder).map_err(|_| overflow())?;
        Ok((encoder.pos - key) as usize)
    }
}

/// A TTree writer for one signed i32 counter and its dependent primitive branches.
pub struct CountedTreeWriter<W> {
    destination: Option<Output<W>>,
    budget: MemoryBudget,
    branches: BudgetArray<Option<Branch>>,
    schema: Schema,
    tree: BudgetBuffer,
    settings: u32,
    compression: Option<CompressedOutput>,
    profile: Profile,
    user_info: Option<Snapshot>,
    info_bytes: usize,
    empty_tree_bytes: usize,
    extent: u64,
    entries: u64,
    stage: WriteStage,
    failure: Option<WriteError>,
    _charge: Reservation,
}

fn valid_name(name: &[u8]) -> bool {
    !name.is_empty()
        && !name
            .iter()
            .any(|byte| matches!(byte, 0 | b'[' | b']' | b'/' | b':'))
}

impl<W: Write + Seek> CountedTreeWriter<W> {
    /// Create a fresh TTree. The writer's basket target applies to the counter.
    /// Dependent branches declare their own independent basket targets.
    pub fn new(
        destination: W,
        tree: &[u8],
        counter: &[u8],
        arrays: &[CountedBranch<'_>],
        mut options: WriteOptions,
    ) -> Result<Self, WriteFailure<W>> {
        let mut destination = Output::new(destination, options.cancellation.take());
        let untouched = WriteProgress {
            stage: WriteStage::Untouched,
            accepted_entries: 0,
            extent: None,
        };
        let prepared = (|| {
            options.check_supplied_durability(false)?;
            super::check_empty(&mut destination)?;
            destination.check("opening counted tree destination", 0)?;
            if tree.is_empty() || tree.contains(&0) || !valid_name(counter) || arrays.is_empty() {
                return Err(Error::codec(
                    ErrorKind::InvalidRequest,
                    "invalid counted tree declaration",
                ));
            }
            for (i, branch) in arrays.iter().enumerate() {
                if !valid_name(branch.name)
                    || branch.name == counter
                    || arrays[..i].iter().any(|prior| prior.name == branch.name)
                    || !(1..=i32::MAX as usize / 4).contains(&branch.basket_entries)
                {
                    return Err(Error::codec(
                        ErrorKind::InvalidRequest,
                        "invalid counted branch declaration",
                    ));
                }
            }
            for field in std::iter::once(counter).chain(arrays.iter().map(|branch| branch.name)) {
                if encode::key_bytes(b"TBasket", field, tree, true) + 19 > i16::MAX as usize {
                    return Err(overflow());
                }
            }
            let budget = crate::capacity::resolve(options.memory)?;
            let mut compression =
                open_compression(&budget, options.compression, options.parallel_compression)?;
            let mut branches = BudgetArray::empty_slots(
                &budget,
                arrays.len().checked_add(1).ok_or_else(overflow)?,
            )?;
            let mut counter_branch = Branch::new(
                &budget,
                counter,
                Payload::Primitive(PrimitiveType::I32),
                None,
                &[],
                options.basket_entries,
            )?;
            counter_branch.maximum = Some(0);
            branches.as_mut_slice()[0] = Some(counter_branch);
            let mut classes = PrimitiveType::I32.leaf().class.mask();
            for (branch, slot) in arrays.iter().zip(&mut branches.as_mut_slice()[1..]) {
                classes |= branch.primitive.leaf().class.mask();
                *slot = Some(Branch::new(
                    &budget,
                    branch.name,
                    Payload::Primitive(branch.primitive),
                    Some((counter, 0)),
                    branch.inner_dimensions,
                    branch.basket_entries,
                )?);
            }
            let profile = Profile::Fixed(classes);
            let charge = budget.reserve(
                (size_of::<Self>() - size_of::<Option<W>>()) as u64
                    + profile.resident_bytes()
                    + 256,
            )?;
            let schema = Schema::build_graph(
                &budget,
                tree,
                &[],
                std::iter::once((
                    counter,
                    Some(Shape::Primitive(PrimitiveType::I32)),
                    std::iter::empty(),
                    None,
                    [].iter().copied(),
                    None,
                ))
                .chain(arrays.iter().map(|branch| {
                    (
                        branch.name,
                        Some(Shape::Sequence),
                        std::iter::empty(),
                        None,
                        branch.inner_dimensions.iter().copied(),
                        Some(branch.primitive),
                    )
                })),
                std::iter::once((0, arrays.len() + 1)),
            )?;
            let mut name = budget.allocate_buffer(tree.len())?;
            name.as_mut_slice().copy_from_slice(tree);
            let settings = options.compression.settings();
            let info_bytes = profile.size(&[]).map_err(|_| overflow())?;
            let empty_tree_bytes = TreeMetadata {
                class: TreeClass::Tree,
                tree,
                branches: branches.as_slice(),
                entries: 0,
                settings,
                user_info: None,
            }
            .size()?;
            if let Some(compression) = &mut compression {
                let metadata = compressed::metadata_stage(
                    encode::key_bytes(b"TTree", tree, b"", false),
                    empty_tree_bytes,
                    info_bytes,
                );
                compression.apply(compression.reserve(
                    &budget,
                    empty_tree_bytes.max(info_bytes),
                    metadata,
                    0,
                )?);
            }
            Ok((
                budget,
                branches,
                schema,
                name,
                settings,
                compression,
                profile,
                info_bytes,
                empty_tree_bytes,
                charge,
            ))
        })();
        let (
            budget,
            branches,
            schema,
            tree,
            settings,
            compression,
            profile,
            info_bytes,
            empty_tree_bytes,
            charge,
        ) = match prepared {
            Ok(parts) => parts,
            Err(error) => {
                return Err(WriteFailure {
                    destination: destination.into_inner(),
                    error: error.into(),
                    progress: untouched,
                });
            }
        };
        let result = (|| {
            destination.seek(SeekFrom::Start(0))?;
            Encoder {
                sink: &mut destination,
                pos: 0,
                base: 0,
            }
            .prefix(settings)?;
            destination.check_io()
        })();
        if let Err(cause) = result {
            let error = Error::io("writing counted tree bootstrap", 0, 0, cause);
            let progress = WriteProgress {
                stage: destination.bootstrap_stage(&error),
                ..untouched
            };
            return Err(WriteFailure {
                destination: destination.into_inner(),
                progress,
                error: WriteError {
                    error: Rc::new(error),
                    schema: Some(schema),
                    progress: Some(progress),
                },
            });
        }
        Ok(Self {
            destination: Some(destination),
            budget,
            branches,
            schema,
            tree,
            settings,
            compression,
            profile,
            user_info: None,
            info_bytes,
            empty_tree_bytes,
            extent: encode::PREFIX_END,
            entries: 0,
            stage: WriteStage::Incomplete,
            failure: None,
            _charge: charge,
        })
    }

    pub fn schema(&self) -> &Schema {
        &self.schema
    }
    pub fn entries(&self) -> u64 {
        self.entries
    }
    pub fn memory_budget(&self) -> MemoryBudget {
        self.budget.clone()
    }
    pub fn accounting(&self) -> Accounting {
        self.budget.snapshot()
    }
    pub fn state(&self) -> WriterState {
        if self.failure.is_some() {
            WriterState::Failed
        } else {
            WriterState::Open
        }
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
            for branch in self.branches.as_mut_slice().iter_mut().flatten() {
                branch.pending.release();
                branch.offsets.release();
                branch.index.release();
            }
            self.compression = None;
            self.user_info = None;
        }
        let error = self.wrap(error, true);
        self.failure = Some(error.clone());
        error
    }

    fn check_open(&mut self) -> Result<(), WriteError> {
        match &self.failure {
            Some(error) => Err(error.clone()),
            None => self.check_cancelled("continuing counted tree output"),
        }
    }

    fn check_cancelled(&mut self, context: &'static str) -> Result<(), WriteError> {
        self.destination
            .as_ref()
            .expect("writer destination")
            .check(context, self.extent)
            .map_err(|error| self.fail(error))
    }

    fn validate(&self, counts: &[i32], columns: &[CountedValues<'_>]) -> Result<u32, Error> {
        let bad = |reason| Error::codec(ErrorKind::InvalidRequest, reason);
        if columns.len() + 1 != self.branches.as_slice().len() {
            return Err(bad("missing or extra counted branch columns"));
        }
        let previous = self.branches.as_slice()[0]
            .as_ref()
            .and_then(|branch| branch.maximum)
            .expect("declared counter");
        let maximum = counts.iter().try_fold(previous, |maximum, &count| {
            u32::try_from(count)
                .map(|count| maximum.max(count))
                .map_err(|_| bad("negative writer count"))
        })?;
        let required = counts.len().checked_add(1).ok_or_else(overflow)?;
        for (input, field) in columns.iter().zip(self.schema.fields().skip(1)) {
            if field.sequence_primitive() != Some(input.values.kind())
                || field.inner_dimensions() != Some(input.inner_dimensions)
                || input.offsets.len() != required
                || input.offsets.first() != Some(&0)
            {
                return Err(bad(
                    "counted branch type, dimensions, or offset coverage mismatch",
                ));
            }
            for (pair, &count) in input.offsets.windows(2).zip(counts) {
                if pair[1].checked_sub(pair[0]) != Some(count as usize) {
                    return Err(bad("counted branch extent differs from counter"));
                }
            }
            let elements: usize = input.inner_dimensions.iter().product();
            if input.offsets[required - 1].checked_mul(elements) != Some(input.values.len()) {
                return Err(bad(
                    "counted branch primitive value extent differs from offsets",
                ));
            }
        }
        Ok(maximum)
    }

    fn admit_counts(&mut self, counts: &[i32]) -> Result<usize, WriteError> {
        self.entries
            .checked_add(counts.len() as u64)
            .filter(|&entries| entries <= i64::MAX as u64)
            .ok_or_else(|| self.wrap(overflow(), false))?;
        let branches = self.branches.as_slice().iter().flatten();
        let combined = counts.len().saturating_add(
            branches
                .clone()
                .map(|branch| branch.rows)
                .max()
                .unwrap_or(0),
        );
        let mut limit = branches
            .map(|branch| branch.target)
            .max()
            .expect("counter branch");
        loop {
            match self.preflight(counts, limit) {
                Ok(()) => return Ok(limit),
                Err(error)
                    if limit > 1
                        && (error.kind == ErrorKind::ResourceLimit
                            || error.context == BASKET_CAPACITY) =>
                {
                    limit = (limit.min(combined) / 2).max(1);
                }
                Err(error) => return Err(self.wrap(error, false)),
            }
        }
    }

    fn preflight(&mut self, counts: &[i32], limit: usize) -> Result<(), Error> {
        let mut growth = BudgetArray::empty_slots(&self.budget, self.branches.as_slice().len())?;
        let mut slots = growth.as_mut_slice().iter_mut();
        let compression_growth = self.admit_output(
            counts,
            limit,
            self.user_info.as_ref(),
            self.info_bytes,
            |branch, needed| {
                *slots.next().expect("branch growth slot") =
                    Some(branch.reserve(&self.budget, needed, self.extent)?);
                Ok(())
            },
        )?;
        for (branch, slot) in self
            .branches
            .as_mut_slice()
            .iter_mut()
            .flatten()
            .zip(growth.as_mut_slice())
        {
            branch.apply(slot.take().expect("admitted branch growth"));
        }
        if let Some(growth) = compression_growth {
            self.compression
                .as_mut()
                .expect("compression output")
                .apply(growth);
        }
        Ok(())
    }

    fn admit_output(
        &self,
        counts: &[i32],
        limit: usize,
        snapshot: Option<&Snapshot>,
        info_bytes: usize,
        mut reserve: impl FnMut(&Branch, PendingSize) -> Result<(), Error>,
    ) -> Result<Option<compressed::BufferGrowth>, Error> {
        let tree_key = encode::key_bytes(b"TTree", self.tree.as_slice(), b"", false);
        let mut metadata_body =
            self.empty_tree_bytes + snapshot.map_or(0, Snapshot::added_tree_bytes);
        let mut output_body = 0;
        let mut end = self.extent;
        for branch in self.branches.as_slice().iter().flatten() {
            let needed = branch.pending_size(counts.iter().copied(), limit)?;
            let header =
                encode::basket_key_bytes(&branch.names(self.tree.as_slice(), self.settings));
            if needed
                .body
                .checked_add(header)
                .is_none_or(|size| size > i32::MAX as usize)
            {
                return Err(Error::codec(ErrorKind::InvalidRequest, BASKET_CAPACITY));
            }
            let added_index = needed
                .baskets
                .saturating_sub(9)
                .checked_mul(20)
                .ok_or_else(overflow)?;
            metadata_body = metadata_body
                .checked_add(added_index)
                .filter(|&size| size + tree_key + 8 < 0x4000_0000)
                .ok_or_else(overflow)?;
            end = end
                .checked_add(needed.payload_bytes)
                .and_then(|end| end.checked_add(needed.future as u64 * header as u64))
                .ok_or_else(overflow)?;
            output_body = output_body.max(needed.body);
            reserve(branch, needed)?;
        }
        let finish_bytes = 2 * (tree_key + 8)
            + metadata_body
            + info_bytes
            + encode::key_bytes(b"TList", b"StreamerInfo", b"Doubly linked list", true)
            + 2 * encode::key_bytes(b"TFile", encode::FILE_NAME, b"", true)
            + 30;
        if end
            .checked_add(finish_bytes as u64)
            .is_none_or(|total| total > encode::MAX_FILE_EXTENT)
        {
            return Err(overflow());
        }
        self.compression
            .as_ref()
            .map(|compression| {
                compression.reserve(
                    &self.budget,
                    output_body.max(metadata_body).max(info_bytes),
                    compressed::metadata_stage(tree_key, metadata_body, info_bytes),
                    self.extent,
                )
            })
            .transpose()
    }

    /// Set or replace the tree's UserInfo, or clear it with `None`.
    pub fn set_user_info(&mut self, input: Option<&UserInfoBuilder<'_>>) -> Result<(), WriteError> {
        self.set_user_info_with_registry(input, &EncoderRegistry::standard())
    }

    /// Attach UserInfo containing records bound through the supplied encoder registry.
    pub fn set_user_info_with_registry(
        &mut self,
        input: Option<&UserInfoBuilder<'_>>,
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.update_user_info(input.map(SnapshotInput::Build), registry)
    }

    /// Re-encode the source list with fresh ROOT references. `None` clears the list.
    pub fn copy_user_info(
        &mut self,
        source: Option<&UserInfo>,
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.update_user_info(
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
        source: &UserInfo,
        positions: &[usize],
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.update_user_info(
            Some(SnapshotInput::Copy {
                source,
                positions: Some(positions),
            }),
            registry,
        )
    }

    fn update_user_info(
        &mut self,
        input: Option<SnapshotInput<'_>>,
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.check_open()?;
        let (snapshot, info_bytes, growth) = (|| {
            let snapshot = input
                .map(|input| Snapshot::prepare(&self.budget, input, registry, self.profile, &[]))
                .transpose()?;
            let extra = snapshot
                .as_ref()
                .map_or(&[][..], Snapshot::extra_declarations);
            let info_bytes = self.profile.size(extra).map_err(|_| overflow())?;
            let growth = self.admit_output(
                &[],
                usize::MAX,
                snapshot.as_ref(),
                info_bytes,
                |_, _| Ok(()),
            )?;
            Ok((snapshot, info_bytes, growth))
        })()
        .map_err(|error| self.wrap(error, false))?;
        self.check_cancelled("accepting counted TTree UserInfo")?;
        self.user_info = snapshot;
        self.info_bytes = info_bytes;
        if let Some(growth) = growth {
            self.compression
                .as_mut()
                .expect("compression output")
                .apply(growth);
        }
        Ok(())
    }

    /// Append an explicit shared counter and all its dependent columns. The
    /// entire input's types, fixed dimensions and entry boundaries are checked
    /// before any row from the append is accepted.
    pub fn append(
        &mut self,
        counts: &[i32],
        columns: &[CountedValues<'_>],
    ) -> Result<(), WriteError> {
        self.check_open()?;
        let maximum = self
            .validate(counts, columns)
            .map_err(|error| self.wrap(error, false))?;
        if counts.is_empty() {
            return Ok(());
        }
        let target = self.admit_counts(counts)?;
        self.flush_baskets(Some(target))
            .map_err(|error| self.fail(error))?;
        for (row, count) in counts.iter().copied().enumerate() {
            self.check_cancelled("accepting counted tree entry")?;
            let (counter, branches) = self
                .branches
                .as_mut_slice()
                .split_first_mut()
                .expect("declared counter");
            let counter = counter.as_mut().expect("declared counter");
            counter.append_values(PrimitiveSlice::I32(&[count]));
            counter.rows += 1;
            for (branch, input) in branches.iter_mut().flatten().zip(columns) {
                branch.offsets.as_mut_slice()[branch.rows] = branch.used as u32;
                let start = input.offsets[row] * branch.elements;
                let stop = input.offsets[row + 1] * branch.elements;
                branch.append_values(input.values.range(start..stop));
                branch.rows += 1;
            }
            self.entries += 1;
            self.flush_baskets(Some(target))
                .map_err(|error| self.fail(error))?;
        }
        self.branches.as_mut_slice()[0]
            .as_mut()
            .expect("counter")
            .maximum = Some(maximum);
        self.check_cancelled("completing counted tree append")
    }

    fn flush_baskets(&mut self, limit: Option<usize>) -> Result<(), Error> {
        let mut output = Encoder {
            sink: self.destination.as_mut().expect("writer destination"),
            pos: self.extent,
            base: self.extent,
        };
        for branch in self.branches.as_mut_slice().iter_mut().flatten() {
            if limit.is_none_or(|limit| branch.rows >= branch.target.min(limit)) {
                output
                    .sink
                    .check("starting counted output basket", output.pos)?;
                branch.flush(
                    &mut output,
                    self.tree.as_slice(),
                    self.settings,
                    self.compression.as_mut(),
                    self.entries,
                )?;
            }
        }
        self.extent = output.pos;
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), WriteError> {
        self.check_open()?;
        self.flush_baskets(None).map_err(|error| self.fail(error))?;
        for branch in self.branches.as_mut_slice().iter_mut().flatten() {
            branch.pending.release();
            branch.offsets.release();
        }
        self.flush_destination()?;
        self.check_cancelled("completing counted tree flush")
    }

    fn flush_destination(&mut self) -> Result<(), WriteError> {
        self.destination
            .as_mut()
            .expect("writer destination")
            .flush()
            .map_err(|cause| {
                self.fail(Error::io(
                    "flushing counted tree destination",
                    self.extent,
                    0,
                    cause,
                ))
            })
    }

    fn finalize(&mut self) -> Result<(), Error> {
        let tree = TreeMetadata {
            class: TreeClass::Tree,
            tree: self.tree.as_slice(),
            branches: self.branches.as_slice(),
            entries: self.entries,
            settings: self.settings,
            user_info: self.user_info.as_ref(),
        };
        let key = KeyRecord {
            class: b"TTree",
            name: tree.tree,
            title: b"",
            decoded: tree.size()?,
            body: KeyBody::Counted(tree),
        };
        let catalogue = KeyRecord {
            class: b"TList",
            name: b"StreamerInfo",
            title: b"Doubly linked list",
            decoded: self.info_bytes,
            body: KeyBody::StreamerInfo {
                profile: self.profile,
                extra: self
                    .user_info
                    .as_ref()
                    .map_or(&[][..], Snapshot::extra_declarations),
            },
        };
        self.extent = compressed::finalize(
            self.destination.as_mut().expect("writer destination"),
            self.extent,
            &key,
            &catalogue,
            self.compression.as_mut(),
            self.settings,
        )?;
        self.stage = WriteStage::Finalized;
        Ok(())
    }

    pub fn finish(mut self) -> Result<Finished<W>, WriteFailure<W>> {
        let result = self
            .check_open()
            .and_then(|()| self.flush_baskets(None).map_err(|error| self.fail(error)))
            .and_then(|()| self.finalize().map_err(|error| self.fail(error)))
            .and_then(|()| self.flush_destination())
            .and_then(|()| {
                self.stage = WriteStage::Flushed;
                self.check_cancelled("completing finalized counted tree")
            });
        let progress = self.progress(result.is_err());
        let destination = self
            .destination
            .take()
            .expect("writer destination")
            .into_inner();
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

    pub fn abort(mut self) -> Result<Aborted<W>, WriteFailure<W>> {
        let _ = self.check_open();
        let progress = self.progress(self.failure.is_some());
        let destination = self
            .destination
            .take()
            .expect("writer destination")
            .into_inner();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_width_sizing_keeps_an_oversized_pending_basket_without_visiting_rows() {
        let budget = MemoryBudget::new(1 << 20).unwrap();
        let mut branch = Branch::new(
            &budget,
            b"value",
            Payload::Primitive(PrimitiveType::I32),
            None,
            &[],
            16,
        )
        .unwrap();
        branch.rows = 11;
        branch.used = 44;
        let counts = (0..9).map(|_| panic!("unexpected scalar count lookup"));
        let size = branch.pending_size(counts, 4).unwrap();
        assert_eq!(size.body, 44);
        assert_eq!(size.payload_bytes, 80);
        assert_eq!(size.offsets, 0);
        assert_eq!(size.future, 4);
        assert_eq!(size.baskets, 4);
    }
}
