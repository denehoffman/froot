use super::{BASKET_CAPACITY, Branch, Growth, TreeMetadata, overflow};
use crate::resources::BudgetArray;
use crate::writer::compressed::{BufferGrowth, KeyBody, KeyRecord, ZlibOutput, metadata_stage};
use crate::writer::encode::{self, Encoder};
use crate::writer::multi::check_extent;
use crate::writer::{FileWriter, WriteError, WriterConfig};
use crate::{
    Error, ErrorKind, FieldHandle, MemoryBudget, PrimitiveSlice, PrimitiveType, ScanRow, Schema,
    Shape,
};
use std::io::{Seek, Write};

pub(in crate::writer) struct Target {
    branches: BudgetArray<Option<Branch>>,
    empty_metadata_bytes: usize,
    pub(in crate::writer) classes: u16,
}

impl Target {
    pub(in crate::writer) fn new(
        budget: &MemoryBudget,
        tree: &[u8],
        schema: &Schema,
        config: WriterConfig,
    ) -> Result<Self, Error> {
        if schema.is_empty() {
            return Err(Error::codec(
                ErrorKind::Unsupported,
                "tree schema has no writable branches",
            ));
        }
        let mut branches = BudgetArray::empty_slots(budget, schema.len())?;
        let mut classes = 0;
        for (slot, field) in branches.as_mut_slice().iter_mut().zip(schema.fields()) {
            let unsupported = || {
                Error::codec(ErrorKind::Unsupported, "unsupported skim branch layout")
                    .with_field_name(field.name())
            };
            let (kind, dimensions, counter) = match field.shape() {
                Some(Shape::Primitive(kind)) => (kind, &[][..], None),
                Some(Shape::FixedArray(kind)) => (kind, field.dimensions().unwrap_or(&[]), None),
                Some(Shape::Sequence) => {
                    let counter = schema
                        .tree_counter(field.index)
                        .filter(|&i| i < field.index)
                        .and_then(|index| schema.field_at(index))
                        .filter(|field| {
                            matches!(
                                field.shape(),
                                Some(Shape::Primitive(PrimitiveType::I32 | PrimitiveType::U32))
                            )
                        })
                        .ok_or_else(unsupported)?;
                    let kind = field.sequence_primitive().ok_or_else(unsupported)?;
                    (
                        kind,
                        field.inner_dimensions().ok_or_else(unsupported)?,
                        Some(counter.index),
                    )
                }
                _ => return Err(unsupported()),
            };
            let name = field.name();
            if field.children().is_some()
                || name.is_empty()
                || name.contains(&0)
                || ((counter.is_some() || !dimensions.is_empty())
                    && name.iter().any(|byte| matches!(byte, b'[' | b']')))
                || schema.field_named(field.name()).is_err()
                || encode::key_bytes(b"TBasket", field.name(), tree, true) + 19 > i16::MAX as usize
            {
                return Err(unsupported());
            }
            let counter =
                counter.map(|index| (schema.field_at(index).expect("validated counter"), index));
            let counter = counter
                .as_ref()
                .map(|(field, index)| (field.name(), *index));
            if counter.is_some_and(|(name, _)| name.contains(&b']')) {
                return Err(unsupported());
            }
            classes |= kind.leaf().class.mask();
            *slot = Some(
                Branch::new(
                    budget,
                    field.name(),
                    kind,
                    counter,
                    dimensions,
                    config.basket_entries,
                )
                .map_err(|error| error.with_field_name(field.name()))?,
            );
        }
        for field in schema.fields() {
            if let Some(counter) = schema.tree_counter(field.index) {
                branches.as_mut_slice()[counter]
                    .as_mut()
                    .expect("validated counter")
                    .maximum = Some(0);
            }
        }
        let empty_metadata_bytes = TreeMetadata {
            tree,
            branches: branches.as_slice(),
            entries: 0,
            settings: config.compression.settings(),
            user_info: None,
        }
        .size()?;
        Ok(Self {
            branches,
            empty_metadata_bytes,
            classes,
        })
    }

    pub(in crate::writer) fn remaining_output(&self, tree: &[u8]) -> Result<u64, Error> {
        Ok(self
            .measure(tree, usize::MAX, 0, |_| 0, |_, _, _| Ok(()))?
            .extent)
    }

    pub(in crate::writer) fn admit_empty(
        &self,
        budget: &MemoryBudget,
        tree: &[u8],
        compression: Option<&mut ZlibOutput>,
    ) -> Result<(), Error> {
        if let Some(compression) = compression {
            let extent = self.measure(tree, usize::MAX, 0, |_| 0, |_, _, _| Ok(()))?;
            compression.apply(compression.reserve(budget, extent.largest, extent.metadata, 0)?);
        }
        Ok(())
    }

    pub(in crate::writer) fn final_key<'a>(
        &'a self,
        tree: &'a [u8],
        entries: u64,
        settings: u32,
    ) -> Result<KeyRecord<'a>, Error> {
        let metadata = TreeMetadata {
            tree,
            branches: self.branches.as_slice(),
            entries,
            settings,
            user_info: None,
        };
        Ok(KeyRecord {
            class: b"TTree",
            name: tree,
            title: b"",
            decoded: metadata.size()?,
            body: KeyBody::Counted(metadata),
        })
    }

    fn measure(
        &self,
        tree: &[u8],
        limit: usize,
        rows: usize,
        count: impl Fn(usize) -> i32,
        mut reserve: impl FnMut(usize, &Branch, super::PendingSize) -> Result<(), Error>,
    ) -> Result<Extent, Error> {
        let tree_key = encode::key_bytes(b"TTree", tree, b"", true);
        let mut metadata = self.empty_metadata_bytes;
        let mut baskets = 0u64;
        let mut largest = 0;
        for (index, branch) in self.branches.as_slice().iter().flatten().enumerate() {
            let needed = branch.pending_size(std::iter::repeat_n(count(index), rows), limit)?;
            let header = encode::basket_key_bytes(&branch.names(tree, 0));
            if needed
                .body
                .checked_add(header)
                .is_none_or(|size| size > i32::MAX as usize)
            {
                return Err(Error::codec(ErrorKind::InvalidRequest, BASKET_CAPACITY));
            }
            metadata = metadata
                .checked_add(
                    needed
                        .baskets
                        .saturating_sub(9)
                        .checked_mul(20)
                        .ok_or_else(overflow)?,
                )
                .filter(|&bytes| bytes + tree_key + 8 < 0x4000_0000)
                .ok_or_else(overflow)?;
            baskets = baskets
                .checked_add(needed.payload_bytes)
                .and_then(|total| total.checked_add(needed.future as u64 * header as u64))
                .ok_or_else(overflow)?;
            largest = largest.max(needed.body);
            reserve(index, branch, needed)?;
        }
        Ok(Extent {
            extent: baskets
                .checked_add((tree_key + metadata) as u64)
                .ok_or_else(overflow)?,
            largest: largest.max(metadata),
            metadata: metadata_stage(tree_key, metadata, 0),
        })
    }

    fn preflight(
        &mut self,
        output: OutputContext<'_>,
        rows: usize,
        count: impl Fn(usize) -> i32,
        limit: usize,
    ) -> Result<(), Error> {
        let OutputContext {
            budget,
            tree,
            start,
            tail,
            compression,
        } = output;
        let mut growth =
            BudgetArray::<Option<Growth>>::empty_slots(budget, self.branches.as_slice().len())?;
        let extent = self.measure(tree, limit, rows, count, |index, branch, mut needed| {
            let exact = needed.body;
            if needed.body > branch.pending.len() {
                needed.body = exact
                    .checked_next_power_of_two()
                    .unwrap_or(exact)
                    .min(i32::MAX as usize);
            }
            let result = branch.reserve(budget, needed, start);
            *growth.as_mut_slice().get_mut(index).expect("growth slot") = Some(match result {
                Err(error) if error.kind == ErrorKind::ResourceLimit && needed.body != exact => {
                    needed.body = exact;
                    branch.reserve(budget, needed, start)?
                }
                result => result?,
            });
            Ok(())
        })?;
        check_extent(start, extent.extent.checked_add(tail).ok_or_else(overflow)?)?;
        let compression_growth: Option<BufferGrowth> = compression
            .as_ref()
            .map(|encoder| encoder.reserve(budget, extent.largest, extent.metadata, start))
            .transpose()?;
        for (branch, growth) in self
            .branches
            .as_mut_slice()
            .iter_mut()
            .flatten()
            .zip(growth.as_mut_slice())
        {
            branch.apply(growth.take().expect("admitted branch growth"));
        }
        if let Some(growth) = compression_growth {
            compression.expect("active compression").apply(growth);
        }
        Ok(())
    }

    fn append(&mut self, inputs: &[Option<Input<'_>>]) {
        for (branch, input) in self
            .branches
            .as_mut_slice()
            .iter_mut()
            .flatten()
            .zip(inputs.iter().flatten())
        {
            if branch.counter.is_some() {
                branch.offsets.as_mut_slice()[branch.rows] = branch.used as u32;
            }
            for index in 0..input.values.len() {
                branch.append(input.values.get(index).expect("validated branch input"));
            }
            branch.rows += 1;
            if let Some(prior) = &mut branch.maximum {
                *prior = (*prior).max(input.count as u32);
            }
        }
    }
}

struct Extent {
    extent: u64,
    largest: usize,
    metadata: usize,
}

struct OutputContext<'a> {
    budget: &'a MemoryBudget,
    tree: &'a [u8],
    start: u64,
    tail: u64,
    compression: Option<&'a mut ZlibOutput>,
}

struct Input<'a> {
    values: PrimitiveSlice<'a>,
    count: i32,
}

impl<W: Write + Seek> FileWriter<W> {
    pub(in crate::writer) fn append_skim_row(&mut self, row: &ScanRow) -> Result<(), WriteError> {
        self.check_open()?;
        if self.entries == i64::MAX as u64 {
            return Err(self.preflight_error(overflow()));
        }
        let inputs = self
            .skim_inputs(row)
            .map_err(|error| self.preflight_error(error))?;
        let limit = self.admit_rows(1, |index| {
            inputs.as_slice()[index]
                .as_ref()
                .expect("validated row")
                .count
        })?;
        if self.pending_tree_rows() >= limit {
            self.flush_skim(false)?;
        }
        self.check_cancelled("accepting TTree skim row")?;
        self.skim
            .as_mut()
            .expect("declared skim")
            .append(inputs.as_slice());
        self.entries += 1;
        Ok(())
    }

    pub(in crate::writer) fn append_scalar_columns(
        &mut self,
        columns: &[PrimitiveSlice<'_>],
    ) -> Result<(), WriteError> {
        self.check_open()?;
        let rows = columns.first().map_or(0, |column| column.len());
        if self.skim.is_none() || columns.len() != self.schema.len() {
            return Err(self.preflight_error(Error::codec(
                ErrorKind::InvalidRequest,
                "scalar columns do not match the declared tree",
            )));
        }
        for (field, column) in self.schema.fields().zip(columns) {
            if field.shape() != Some(Shape::Primitive(column.kind())) || column.len() != rows {
                return Err(self.preflight_error(
                    Error::codec(
                        ErrorKind::InvalidRequest,
                        "TTree column has wrong length or primitive type",
                    )
                    .with_field_name(field.name()),
                ));
            }
        }
        if rows == 0 {
            return Ok(());
        }
        if (rows as u64) > i64::MAX as u64 - self.entries {
            return Err(self.preflight_error(overflow()));
        }
        let limit = self.admit_rows(rows, |_| 0)?;
        let mut copied = 0;
        while copied < rows {
            let pending = self.pending_tree_rows();
            if pending >= limit {
                self.flush_skim(false)?;
            }
            self.check_cancelled("accepting TTree scalar columns")?;
            let take = (limit - self.pending_tree_rows()).min(rows - copied);
            let tree = self.skim.as_mut().expect("declared scalar columns");
            for (branch, column) in tree
                .branches
                .as_mut_slice()
                .iter_mut()
                .flatten()
                .zip(columns)
            {
                for index in copied..copied + take {
                    branch.append(column.get(index).expect("validated column input"));
                }
                branch.rows += take;
            }
            copied += take;
            self.entries += take as u64;
        }
        Ok(())
    }

    fn pending_tree_rows(&self) -> usize {
        self.skim
            .as_ref()
            .expect("declared tree")
            .branches
            .as_slice()[0]
            .as_ref()
            .expect("first branch")
            .rows
    }

    fn admit_rows(
        &mut self,
        rows: usize,
        count: impl Fn(usize) -> i32,
    ) -> Result<usize, WriteError> {
        let mut limit = self.target;
        loop {
            let target = self.skim.as_mut().expect("declared skim");
            let result = target.preflight(
                OutputContext {
                    budget: &self.budget,
                    tree: self.tree.as_slice(),
                    start: self.extent,
                    tail: self.coordinated_tail.unwrap_or(0),
                    compression: self.compression.as_mut(),
                },
                rows,
                &count,
                limit,
            );
            match result {
                Ok(()) => return Ok(limit),
                Err(error)
                    if limit > 1
                        && (error.kind == ErrorKind::ResourceLimit
                            || error.context == BASKET_CAPACITY) =>
                {
                    let pending = target.branches.as_slice()[0]
                        .as_ref()
                        .expect("first branch")
                        .rows;
                    limit = (limit.min(pending.saturating_add(rows)) / 2).max(1);
                }
                Err(error) => return Err(self.preflight_error(error)),
            }
        }
    }

    fn skim_inputs<'r>(&self, row: &'r ScanRow) -> Result<BudgetArray<Option<Input<'r>>>, Error> {
        let incompatible = |name: &[u8]| {
            Error::codec(
                ErrorKind::InvalidRequest,
                "row does not satisfy the tree schema",
            )
            .with_field_name(name)
        };
        if row.schema().len() != self.schema.len() {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "incomplete or incompatible tree row",
            ));
        }
        let view = row.view();
        let target = self.skim.as_ref().expect("declared skim");
        let mut inputs = BudgetArray::empty_slots(&self.budget, self.schema.len())?;
        for ((slot, field), branch) in inputs
            .as_mut_slice()
            .iter_mut()
            .zip(self.schema.fields())
            .zip(target.branches.as_slice().iter().flatten())
        {
            let source = row
                .schema()
                .field_named(field.name())?
                .ok_or_else(|| incompatible(field.name()))?;
            if source.shape() != field.shape()
                || source.dimensions() != field.dimensions()
                || source.sequence_primitive() != field.sequence_primitive()
                || source.inner_dimensions() != field.inner_dimensions()
            {
                return Err(incompatible(field.name()));
            }
            let (values, count) = match field.shape() {
                Some(Shape::Primitive(_)) => {
                    let scalar = view.scalar(&source)?;
                    let count = if branch.maximum.is_some() {
                        counter_value(scalar).ok_or_else(|| incompatible(field.name()))?
                    } else {
                        0
                    };
                    (row.scalar_slice(&source)?, count)
                }
                Some(Shape::FixedArray(_)) => (view.fixed_array(&source)?.values(), 0),
                Some(Shape::Sequence) => {
                    let counter = self
                        .schema
                        .field_at(branch.counter.expect("qualified counter"))
                        .expect("declared counter");
                    let counter = named_counter(row.schema(), &counter)?;
                    let count = counter_value(view.scalar(&counter)?)
                        .ok_or_else(|| incompatible(counter.name()))?;
                    let array = view.primitive_sequence(&source)?;
                    if usize::try_from(count).ok() != Some(array.len()) {
                        return Err(incompatible(field.name()));
                    }
                    (array.values(), count)
                }
                _ => unreachable!("prequalified tree schema"),
            };
            *slot = Some(Input { values, count });
        }
        Ok(inputs)
    }

    pub(in crate::writer) fn flush_skim(&mut self, release: bool) -> Result<(), WriteError> {
        self.check_cancelled("flushing TTree skim baskets")?;
        let mut output = Encoder {
            sink: self.destination.as_mut().expect("writer destination"),
            pos: self.extent,
            base: self.extent,
        };
        let target = self.skim.as_mut().expect("declared skim");
        let result = target
            .branches
            .as_mut_slice()
            .iter_mut()
            .flatten()
            .try_for_each(|branch| {
                branch.flush(
                    &mut output,
                    self.tree.as_slice(),
                    self.compression_settings,
                    self.compression.as_mut(),
                    self.entries,
                )?;
                if release {
                    branch.pending.release();
                    branch.offsets.release();
                }
                Ok(())
            });
        self.extent = output.pos;
        result.map_err(|error| self.failed(error))
    }
}

fn counter_value(value: crate::ScalarValue) -> Option<i32> {
    match value {
        crate::ScalarValue::I32(count) if count >= 0 => Some(count),
        crate::ScalarValue::U32(count) => i32::try_from(count).ok(),
        _ => None,
    }
}

fn named_counter(schema: &Schema, field: &FieldHandle) -> Result<FieldHandle, Error> {
    schema.field_named(field.name())?.ok_or_else(|| {
        Error::codec(
            ErrorKind::InvalidRequest,
            "row is missing the counted array counter",
        )
        .with_field_name(field.name())
    })
}
