use super::{
    BASKET_CAPACITY, Branch, Growth, Payload, Profile, TreeBranchValues, TreeMetadata, object,
    overflow,
};
use crate::resources::BudgetArray;
use crate::ttree::TreeClass;
use crate::writer::compressed::{
    BufferGrowth, CompressedOutput, KeyBody, KeyRecord, metadata_stage,
};
use crate::writer::encode::{self, Encoder};
use crate::writer::input::SkimFields;
use crate::writer::multi::check_extent;
use crate::writer::{FileWriter, WriteError, WriterConfig, user_info::Snapshot};
use crate::{
    Error, ErrorKind, FieldHandle, MemoryBudget, PrimitiveSlice, PrimitiveType, Schema, Shape,
    TreeRow,
};
use std::io::{Seek, Write};

pub(in crate::writer) struct Target {
    pub(in crate::writer) class: TreeClass,
    branches: BudgetArray<Option<Branch>>,
    empty_metadata_bytes: usize,
    pub(in crate::writer) profile: Profile,
    pub(in crate::writer) declarations: Option<crate::writer::multi::Declarations>,
}

impl Target {
    pub(in crate::writer) fn new(
        budget: &MemoryBudget,
        tree: &[u8],
        schema: &Schema,
        registry: &crate::EncoderRegistry,
        config: WriterConfig,
    ) -> Result<Self, Error> {
        if schema.is_empty() {
            return Err(Error::codec(
                ErrorKind::Unsupported,
                "tree schema has no writable branches",
            ));
        }
        let class = TreeClass::from_schema(schema);
        let mut branches = BudgetArray::empty_slots(budget, schema.len())?;
        let mut classes = 0;
        for (slot, field) in branches.as_mut_slice().iter_mut().zip(schema.fields()) {
            let unsupported = || {
                Error::codec(ErrorKind::Unsupported, "unsupported skim branch layout")
                    .with_field_name(field.name())
            };
            if let Some((_, kind)) = class.tuple()
                && field.shape() != Some(Shape::Primitive(kind))
            {
                return Err(unsupported());
            }
            let object = schema.tree_object(field.index);
            let (payload, dimensions, counter) = if let Some(class) = object {
                let plan = object::Plan::new(budget, class, registry, &field)
                    .map_err(|error| error.with_field_name(field.name()))?;
                (Payload::Object(plan), &[][..], None)
            } else if schema.tree_counter(field.index).is_none()
                && let Some(profile) = crate::vector::VectorProfile::skim(&field)
            {
                (Payload::Vector(profile), &[][..], None)
            } else {
                let (kind, dimensions, counter) = match field.shape() {
                    Some(Shape::Primitive(kind)) => (kind, &[][..], None),
                    Some(Shape::FixedArray(kind)) => {
                        (kind, field.dimensions().unwrap_or(&[]), None)
                    }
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
                classes |= kind.leaf().class.mask();
                (Payload::Primitive(kind), dimensions, counter)
            };
            let name = field.name();
            if (object.is_none() && field.children().is_some())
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
            let branch = Branch::new(
                budget,
                field.name(),
                payload,
                counter,
                dimensions,
                config.basket_entries,
            )
            .map_err(|error| error.with_field_name(field.name()))?;
            *slot = Some(branch);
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
            class,
            tree,
            branches: branches.as_slice(),
            entries: 0,
            settings: config.compression.settings(),
            user_info: None,
        }
        .size()?;
        let profile = Profile::Fixed(classes);
        let declarations =
            crate::writer::multi::bind_declarations(budget, profile, &[], |visit| {
                if let Some((wrapper, _)) = class.tuple() {
                    visit(wrapper)?;
                }
                if branches
                    .as_slice()
                    .iter()
                    .flatten()
                    .any(|branch| matches!(branch.payload, Payload::Vector(_)))
                {
                    for class in crate::writer::vector_metadata::CLASSES {
                        visit(class)?;
                    }
                }
                let mut objects = branches
                    .as_slice()
                    .iter()
                    .flatten()
                    .filter_map(|branch| branch.payload.object())
                    .peekable();
                if objects.peek().is_some() {
                    for class in crate::writer::metadata::object_branch_classes() {
                        visit(class)?;
                    }
                }
                for plan in objects {
                    plan.visit_declarations(visit)?;
                }
                Ok(())
            })?;
        Ok(Self {
            class,
            branches,
            empty_metadata_bytes,
            profile,
            declarations,
        })
    }

    pub(in crate::writer) fn output_extent(
        &self,
        tree: &[u8],
        user_info: Option<&Snapshot>,
    ) -> Result<Extent, Error> {
        self.measure(tree, user_info, usize::MAX, 0, |_, _| 0, |_, _, _| Ok(()))
    }

    pub(in crate::writer) fn admit_empty(
        &self,
        budget: &MemoryBudget,
        tree: &[u8],
        compression: Option<&mut CompressedOutput>,
    ) -> Result<(), Error> {
        if let Some(compression) = compression {
            let extent = self.output_extent(tree, None)?;
            let tree_key = encode::key_bytes(self.class.name(), tree, b"", true);
            let metadata = metadata_stage(tree_key, extent.tree_body, 0);
            compression.apply(compression.reserve(budget, extent.largest, metadata, 0)?);
        }
        Ok(())
    }

    pub(in crate::writer) fn final_key<'a>(
        &'a self,
        tree: &'a [u8],
        entries: u64,
        settings: u32,
        user_info: Option<&'a Snapshot>,
    ) -> Result<KeyRecord<'a>, Error> {
        let metadata = TreeMetadata {
            class: self.class,
            tree,
            branches: self.branches.as_slice(),
            entries,
            settings,
            user_info,
        };
        Ok(KeyRecord {
            class: self.class.name(),
            name: tree,
            title: b"",
            decoded: metadata.size()?,
            body: KeyBody::Counted(metadata),
        })
    }

    fn measure(
        &self,
        tree: &[u8],
        user_info: Option<&Snapshot>,
        limit: usize,
        rows: usize,
        count: impl Fn(usize, usize) -> i32,
        mut reserve: impl FnMut(usize, &Branch, super::PendingSize) -> Result<(), Error>,
    ) -> Result<Extent, Error> {
        let tree_key = encode::key_bytes(self.class.name(), tree, b"", true);
        let mut metadata = self
            .empty_metadata_bytes
            .checked_add(user_info.map_or(0, Snapshot::added_tree_bytes))
            .ok_or_else(overflow)?;
        let mut baskets = 0u64;
        let mut largest = 0;
        for (index, branch) in self.branches.as_slice().iter().flatten().enumerate() {
            let needed = branch.pending_size((0..rows).map(|row| count(index, row)), limit)?;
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
            tree_body: metadata,
        })
    }

    fn preflight(
        &mut self,
        output: OutputContext<'_>,
        rows: usize,
        count: impl Fn(usize, usize) -> i32,
        limit: usize,
    ) -> Result<(), Error> {
        let OutputContext {
            budget,
            tree,
            start,
            tail,
            compression,
            user_info,
        } = output;
        let mut growth =
            BudgetArray::<Option<Growth>>::empty_slots(budget, self.branches.as_slice().len())?;
        let reserve = |index, branch: &Branch, mut needed: super::PendingSize| {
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
        };
        let extent = self.measure(tree, user_info, limit, rows, count, reserve)?;
        check_extent(start, extent.extent.checked_add(tail).ok_or_else(overflow)?)?;
        let tree_key = encode::key_bytes(self.class.name(), tree, b"", true);
        let metadata = metadata_stage(tree_key, extent.tree_body, 0);
        let compression_growth: Option<BufferGrowth> = compression
            .as_ref()
            .map(|encoder| encoder.reserve(budget, extent.largest, metadata, start))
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
            let (values, count) = match input {
                Input::Primitive { values, count } => (values, count),
                Input::Vector { values, bytes } => {
                    branch.offsets.as_mut_slice()[branch.rows] = branch.used as u32;
                    let end = branch.used + *bytes as usize;
                    let entry = &mut branch.pending.as_mut_slice()[branch.used..end];
                    crate::vector::write_frame_header(entry, *bytes as usize - 6);
                    entry[6..10].copy_from_slice(&(values.len() as u32).to_be_bytes());
                    values.write_be(&mut entry[10..]);
                    branch.used = end;
                    branch.rows += 1;
                    continue;
                }
                Input::Object(object) => {
                    object.append(branch);
                    continue;
                }
            };
            if branch.counter.is_some() {
                branch.offsets.as_mut_slice()[branch.rows] = branch.used as u32;
            }
            branch.append_values(*values);
            branch.rows += 1;
            if let Some(prior) = &mut branch.maximum {
                *prior = (*prior).max(*count as u32);
            }
        }
    }
}

pub(in crate::writer) struct Extent {
    pub(in crate::writer) extent: u64,
    pub(in crate::writer) largest: usize,
    pub(in crate::writer) tree_body: usize,
}

struct OutputContext<'a> {
    budget: &'a MemoryBudget,
    tree: &'a [u8],
    start: u64,
    tail: u64,
    compression: Option<&'a mut CompressedOutput>,
    user_info: Option<&'a Snapshot>,
}

enum Input<'a> {
    Primitive {
        values: PrimitiveSlice<'a>,
        count: i32,
    },
    Vector {
        values: PrimitiveSlice<'a>,
        bytes: i32,
    },
    Object(object::Encoded),
}

impl Input<'_> {
    fn count(&self) -> i32 {
        match self {
            Self::Primitive { count, .. } => *count,
            Self::Vector { bytes, .. } => *bytes,
            Self::Object(encoded) => encoded.size(),
        }
    }
}

impl<W: Write + Seek> FileWriter<W> {
    pub(in crate::writer) fn append_skim_row(
        &mut self,
        row: &impl TreeRow,
    ) -> Result<(), WriteError> {
        self.check_open()?;
        if self.entries == i64::MAX as u64 {
            return Err(self.preflight_error(overflow()));
        }
        let inputs = self
            .skim_inputs(row)
            .map_err(|error| self.preflight_error(error))?;
        let limit = self.admit_rows(1, |index, _| {
            inputs.as_slice()[index]
                .as_ref()
                .expect("validated row")
                .count()
        })?;
        if self.pending_tree_rows() >= limit {
            self.flush_skim(false)?;
        }
        self.check_cancelled("accepting TTree skim row")?;
        self.plan
            .skim_mut()
            .expect("declared skim")
            .append(inputs.as_slice());
        self.entries += 1;
        Ok(())
    }

    pub(in crate::writer) fn append_branch_columns<'v>(
        &mut self,
        len: usize,
        column: impl Fn(usize) -> TreeBranchValues<'v>,
    ) -> Result<(), WriteError> {
        self.check_open()?;
        if self.plan.skim().is_none() || len == 0 || len != self.schema.len() {
            return Err(self.preflight_error(Error::codec(
                ErrorKind::InvalidRequest,
                "columns do not match the declared tree",
            )));
        }
        let rows = self.validate_columns(&column)?;
        if (rows as u64) > i64::MAX as u64 - self.entries {
            return Err(self.preflight_error(overflow()));
        }
        if rows == 0 {
            return Ok(());
        }
        // Encode before admission so a malformed later object cannot leave a
        // prefix of this batch accepted. Primitive columns remain borrowed.
        let mut staged = BudgetArray::empty_slots(
            &self.budget,
            if (0..len).any(|i| matches!(column(i), TreeBranchValues::Object(_))) {
                len
            } else {
                0
            },
        )
        .map_err(|error| self.preflight_error(error))?;
        for (index, slot) in staged.as_mut_slice().iter_mut().enumerate() {
            if let TreeBranchValues::Object(records) = column(index) {
                let mut objects = BudgetArray::empty_slots(&self.budget, rows)
                    .map_err(|error| self.preflight_error(error))?;
                for (row, value) in objects.as_mut_slice().iter_mut().enumerate() {
                    self.check_cancelled("encoding TTree object column")?;
                    let branch = self.plan.skim().expect("tree").branches.as_slice()[index]
                        .as_ref()
                        .expect("object branch");
                    *value = Some(
                        branch
                            .payload
                            .object()
                            .expect("validated object")
                            .stage(
                                &self.budget,
                                records.row(row).expect("validated object row"),
                            )
                            .map_err(|error| {
                                self.preflight_error(error.with_field_name(branch.name()))
                            })?,
                    );
                }
                *slot = Some(objects);
            }
        }
        let limit = self.admit_rows(rows, |index, row| match column(index) {
            TreeBranchValues::Object(_) => staged.as_slice()[index]
                .as_ref()
                .expect("staged column")
                .as_slice()[row]
                .as_ref()
                .expect("staged object")
                .size(),
            TreeBranchValues::Scalar(_) => 0,
            TreeBranchValues::Counted(input) => {
                (input.offsets[row + 1] - input.offsets[row]) as i32
            }
        })?;
        let mut copied = 0;
        while copied < rows {
            let pending = self.pending_tree_rows();
            if pending >= limit {
                self.flush_skim(false)?;
            }
            self.check_cancelled("accepting TTree branch columns")?;
            let take = (limit - self.pending_tree_rows()).min(rows - copied);
            let tree = self.plan.skim_mut().expect("declared branch columns");
            for (index, branch) in tree
                .branches
                .as_mut_slice()
                .iter_mut()
                .flatten()
                .enumerate()
            {
                if let Some(Some(objects)) = staged.as_slice().get(index) {
                    for object in objects.as_slice()[copied..copied + take].iter().flatten() {
                        object.append(branch);
                    }
                } else {
                    append_column(branch, column(index), copied..copied + take);
                }
            }
            copied += take;
            self.entries += take as u64;
        }
        Ok(())
    }

    fn validate_columns<'v>(
        &self,
        column: &impl Fn(usize) -> TreeBranchValues<'v>,
    ) -> Result<usize, WriteError> {
        let rows = match column(0) {
            TreeBranchValues::Scalar(values) => values.len(),
            TreeBranchValues::Object(records) => records.len(),
            TreeBranchValues::Counted(_) => {
                return Err(self.preflight_error(Error::codec(
                    ErrorKind::InvalidRequest,
                    "first TTree column cannot be counted",
                )));
            }
        };
        let branches = self.plan.skim().expect("declared tree").branches.as_slice();
        for (index, field) in self.schema.fields().enumerate() {
            let valid = match column(index) {
                TreeBranchValues::Object(records) => {
                    records.len() == rows
                        && branches[index]
                            .as_ref()
                            .and_then(|branch| branch.payload.object())
                            .is_some_and(|object| object.accepts(records))
                }
                TreeBranchValues::Scalar(values) => {
                    field.shape() == Some(Shape::Primitive(values.kind())) && values.len() == rows
                }
                TreeBranchValues::Counted(input) => {
                    let branch = branches[index].as_ref().expect("declared branch");
                    branch.counter.is_some_and(|counter| {
                        let TreeBranchValues::Scalar(counts) = column(counter) else {
                            return false;
                        };
                        input.offsets.len().checked_sub(1) == Some(rows)
                            && input.offsets.first() == Some(&0)
                            && field.inner_dimensions() == Some(input.inner_dimensions)
                            && matches!(branch.payload, Payload::Primitive(kind) if kind == input.values.kind())
                            && input.offsets[rows].checked_mul(branch.elements)
                                == Some(input.values.len())
                            && input.offsets.windows(2).enumerate().all(|(row, offsets)| {
                                let expected = counts
                                    .get(row)
                                    .and_then(counter_value)
                                    .map(|value| value as usize);
                                expected.is_some() && offsets[1].checked_sub(offsets[0]) == expected
                            })
                    })
                }
            };
            if !valid {
                return Err(self.preflight_error(
                    Error::codec(
                        ErrorKind::InvalidRequest,
                        "TTree column does not match its declaration or counter",
                    )
                    .with_field_name(field.name()),
                ));
            }
        }
        Ok(rows)
    }

    fn pending_tree_rows(&self) -> usize {
        self.plan.skim().expect("declared tree").branches.as_slice()[0]
            .as_ref()
            .expect("first branch")
            .rows
    }

    fn admit_rows(
        &mut self,
        rows: usize,
        count: impl Fn(usize, usize) -> i32,
    ) -> Result<usize, WriteError> {
        let mut limit = self.target;
        loop {
            let target = self.plan.skim_mut().expect("declared skim");
            let result = target.preflight(
                OutputContext {
                    budget: &self.budget,
                    tree: self.tree.as_slice(),
                    start: self.extent,
                    tail: self.coordinated_tail.unwrap_or(0),
                    compression: self.compression.as_mut(),
                    user_info: self.user_info.as_ref(),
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

    fn skim_inputs<'r>(
        &self,
        row: &'r impl TreeRow,
    ) -> Result<BudgetArray<Option<Input<'r>>>, Error> {
        let incompatible = |name: &[u8]| {
            Error::codec(
                ErrorKind::InvalidRequest,
                "row does not satisfy the tree schema",
            )
            .with_field_name(name)
        };
        let fields = SkimFields::new(
            row.input_schema(),
            &self.schema,
            "incomplete or incompatible tree row",
        )?;

        let target = self.plan.skim().expect("declared skim");
        let mut inputs = BudgetArray::empty_slots(&self.budget, self.schema.len())?;
        for ((slot, field), branch) in inputs
            .as_mut_slice()
            .iter_mut()
            .zip(self.schema.fields())
            .zip(target.branches.as_slice().iter().flatten())
        {
            let source = fields
                .get(&field)?
                .ok_or_else(|| incompatible(field.name()))?;
            if let Some(plan) = branch.payload.object() {
                // A lazy full-tree row has the discovery schema. Its source
                // class is known before the record fields have been decoded.
                if source.shape() != Some(Shape::Record)
                    && source.schema().tree_object(source.index) != Some(plan.class())
                {
                    return Err(incompatible(field.name()));
                }
                *slot = Some(Input::Object(
                    plan.stage(&self.budget, row.input_record(&source)?)
                        .map_err(|error| error.with_field_name(field.name()))?,
                ));
                continue;
            }
            if source.shape() != field.shape()
                || source.dimensions() != field.dimensions()
                || source.sequence_primitive() != field.sequence_primitive()
                || source.inner_dimensions() != field.inner_dimensions()
            {
                return Err(incompatible(field.name()));
            }
            if let Payload::Vector(profile) = branch.payload {
                let values = row.input_values(&source)?;
                let bytes = profile
                    .body_bytes(values.len())
                    .map_err(|e| e.with_field_name(field.name()))?
                    + 6;
                *slot = Some(Input::Vector {
                    values,
                    bytes: bytes as i32,
                });
                continue;
            }
            let values = row.input_values(&source)?;
            let count = if branch.maximum.is_some() {
                values
                    .get(0)
                    .and_then(counter_value)
                    .ok_or_else(|| incompatible(field.name()))?
            } else if let Some(counter_index) = branch.counter {
                let target = self
                    .schema
                    .field_at(counter_index)
                    .expect("declared counter");
                let counter = named_counter(&fields, &target)?;
                let count = row
                    .input_values(&counter)?
                    .get(0)
                    .and_then(counter_value)
                    .ok_or_else(|| incompatible(counter.name()))?;
                let (_, width) = self
                    .schema
                    .seq_storage(field.index)
                    .expect("counted primitive");
                if usize::try_from(count)
                    .ok()
                    .and_then(|n| n.checked_mul(width))
                    != Some(values.len())
                {
                    return Err(incompatible(field.name()));
                }
                count
            } else {
                0
            };
            *slot = Some(Input::Primitive { values, count });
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
        let target = self.plan.skim_mut().expect("declared skim");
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

fn append_column(branch: &mut Branch, column: TreeBranchValues<'_>, rows: std::ops::Range<usize>) {
    match column {
        TreeBranchValues::Object(_) => unreachable!("staged object branch"),
        TreeBranchValues::Scalar(values) => {
            if let Some(maximum) = &mut branch.maximum {
                for row in rows.clone() {
                    let value = values.get(row).expect("validated scalar column");
                    *maximum =
                        (*maximum).max(counter_value(value).expect("validated counter") as u32);
                }
            }
            branch.rows += rows.len();
            branch.append_values(values.range(rows));
        }
        TreeBranchValues::Counted(input) => {
            for row in rows {
                branch.offsets.as_mut_slice()[branch.rows] = branch.used as u32;
                let start = input.offsets[row] * branch.elements;
                let end = input.offsets[row + 1] * branch.elements;
                branch.append_values(input.values.range(start..end));
                branch.rows += 1;
            }
        }
    }
}

fn counter_value(value: crate::ScalarValue) -> Option<i32> {
    match value {
        crate::ScalarValue::I32(count) if count >= 0 => Some(count),
        crate::ScalarValue::U32(count) => i32::try_from(count).ok(),
        _ => None,
    }
}

fn named_counter(fields: &SkimFields<'_>, field: &FieldHandle) -> Result<FieldHandle, Error> {
    fields.get(field)?.ok_or_else(|| {
        Error::codec(
            ErrorKind::InvalidRequest,
            "row is missing the counted array counter",
        )
        .with_field_name(field.name())
    })
}
