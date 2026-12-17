use super::{
    ColumnOutput, DatasetOutput, Encoder, Encoding, ExtentBudget, FieldValues, Output,
    PAGE_CHECKSUM, PageCompression, PageLocation, RNTupleInput, RNTupleVariantTag,
    RNTupleWriteField, encodings, invalid, wire,
};
use crate::{
    Error, ErrorKind, FieldHandle, FieldType, MemoryBudget, PrimitiveSlice, RecordField, Schema,
    Shape,
    resources::BudgetArray,
    rntuple::{BYTE_COLUMN, MAX_VARIANT_CASES, variant_child_name},
};
use std::{
    io::{Seek, Write},
    ops::Range,
};

#[derive(Clone, Copy)]
pub(super) struct Target<'a> {
    pub(super) field: RNTupleWriteField<'a>,
    pub(super) name: &'a [u8],
    pub(super) axes: &'a [usize],
    pub(super) id: u32,
    pub(super) parent: u32,
}

impl<'a> Target<'a> {
    pub(super) fn root(field: RNTupleWriteField<'a>) -> Self {
        Self {
            field,
            name: field.name(),
            axes: field.dimensions(),
            id: 0,
            parent: 0,
        }
    }

    pub(super) fn encodings(self) -> [Option<Encoding>; 2] {
        if self.field.streamed_target().is_some() {
            [Some(Encoding::Index), Some(Encoding::Bytes(BYTE_COLUMN))]
        } else if self.axes.is_empty() {
            encodings(self.field.shape())
        } else {
            [None, None]
        }
    }

    pub(super) fn role(self) -> u16 {
        if self.field.streamed_target().is_some() {
            return 4;
        }
        match self.field.shape() {
            Shape::Sequence | Shape::Optional => 1,
            Shape::Variant => 3,
            Shape::Record => 2,
            _ => 0,
        }
    }
}

pub(super) fn visit_targets<'a, E>(
    fields: impl Iterator<Item = RNTupleWriteField<'a>>,
    mut visit: impl FnMut(Target<'a>) -> Result<(), E>,
) -> Result<(), E> {
    fn walk<'a, E>(
        field: RNTupleWriteField<'a>,
        mut name: &'a [u8],
        mut parent: u32,
        next: &mut u32,
        visit: &mut impl FnMut(Target<'a>) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut axes = field.dimensions();
        let mut id;
        loop {
            id = *next;
            *next += 1;
            visit(Target {
                field,
                name,
                axes,
                id,
                parent,
            })?;
            if axes.is_empty() {
                break;
            }
            parent = id;
            name = b"_0";
            axes = &axes[1..];
        }
        match field {
            RNTupleWriteField::Record { fields, .. } => {
                for field in fields {
                    walk(*field, field.name(), id, next, visit)?;
                }
            }
            RNTupleWriteField::Pair { first, second, .. } => {
                walk(*first, b"_0", id, next, visit)?;
                walk(*second, b"_1", id, next, visit)?;
            }
            RNTupleWriteField::Sequence { element, .. }
            | RNTupleWriteField::Optional { value: element, .. } => {
                walk(*element, b"_0", id, next, visit)?
            }
            RNTupleWriteField::Variant { alternatives, .. } => {
                for &field in alternatives {
                    walk(field, field.name(), id, next, visit)?;
                }
            }
            _ => (),
        }
        Ok(())
    }
    let mut next = 0;
    for field in fields {
        walk(field, field.name(), next, &mut next, &mut visit)?;
    }
    Ok(())
}

pub(super) fn validate_targets<'a>(
    fields: impl Iterator<Item = RNTupleWriteField<'a>>,
    allow_empty_attribute_record: bool,
) -> Result<(), Error> {
    fn validate(
        field: RNTupleWriteField<'_>,
        name: &[u8],
        depth: usize,
        named_type: bool,
    ) -> Result<(), Error> {
        if depth > 64
            || !std::str::from_utf8(name).is_ok_and(crate::rntuple::valid_name)
            || name.len() > wire::MAX_BLOB
        {
            return Err(invalid("invalid RNTuple composite name or nesting depth"));
        }
        match field {
            RNTupleWriteField::Streamed { .. } | RNTupleWriteField::CustomStreamed { .. } => {
                return Err(invalid(
                    "ROOT-streamed fields cannot be combined with native composites",
                ));
            }
            RNTupleWriteField::Record { fields, .. } => {
                if fields.is_empty() || named_type {
                    return Err(invalid(
                        "RNTuple record requires members and an untyped position",
                    ));
                }
                for field in fields {
                    validate(*field, field.name(), depth + 1, false)?;
                }
            }
            RNTupleWriteField::Pair { first, second, .. } => {
                validate(*first, b"_0", depth + 1, true)?;
                validate(*second, b"_1", depth + 1, true)?;
            }
            RNTupleWriteField::Sequence { element, .. }
            | RNTupleWriteField::Optional { value: element, .. } => {
                validate(*element, b"_0", depth + 1, true)?
            }
            RNTupleWriteField::Variant { alternatives, .. } => {
                if alternatives.is_empty() || alternatives.len() > MAX_VARIANT_CASES {
                    return Err(invalid("invalid RNTuple variant alternative count"));
                }
                for (index, &field) in alternatives.iter().enumerate() {
                    if field.name() != variant_child_name(index, &mut [0; 4]) {
                        return Err(invalid("invalid RNTuple variant alternative name or order"));
                    }
                    validate(field, field.name(), depth + 1, true)?;
                }
            }
            _ => (),
        }
        Ok(())
    }
    for field in fields {
        if allow_empty_attribute_record
            && matches!(
                field,
                RNTupleWriteField::Record {
                    name: b"_userData",
                    fields: []
                }
            )
        {
            continue;
        }
        validate(field, field.name(), 0, false)?;
    }
    Ok(())
}

pub(super) fn schema<'a>(
    budget: &MemoryBudget,
    name: &[u8],
    fields: impl ExactSizeIterator<Item = RNTupleWriteField<'a>> + Clone,
) -> Result<Schema, Error> {
    scope(budget, name, fields.map(|field| (field, field.name())))
}

fn scope<'a>(
    budget: &MemoryBudget,
    name: &[u8],
    fields: impl ExactSizeIterator<Item = (RNTupleWriteField<'a>, &'a [u8])> + Clone,
) -> Result<Schema, Error> {
    fn elements(budget: &MemoryBudget, element: RNTupleWriteField<'_>) -> Result<Schema, Error> {
        match element {
            RNTupleWriteField::Pair { first, second, .. } => scope(
                budget,
                b"",
                [(*first, b"_0".as_slice()), (*second, b"_1".as_slice())].into_iter(),
            ),
            _ => scope(budget, b"", std::iter::once((element, b"_0".as_slice()))),
        }
    }
    let mut children = BudgetArray::empty_slots(budget, fields.len())?;
    for ((field, name), child) in fields.clone().zip(children.as_mut_slice()) {
        *child = match field {
            RNTupleWriteField::Record { fields, .. } => {
                Some(schema(budget, name, fields.iter().copied())?)
            }
            RNTupleWriteField::Pair { .. } => Some(elements(budget, field)?),
            RNTupleWriteField::Sequence { element, .. }
                if !matches!(element, RNTupleWriteField::Native(_)) =>
            {
                Some(elements(budget, *element)?)
            }
            RNTupleWriteField::Optional { value, .. } => Some(scope(
                budget,
                b"",
                std::iter::once((*value, b"_0".as_slice())),
            )?),
            RNTupleWriteField::Variant { alternatives, .. } => {
                Some(schema(budget, b"", alternatives.iter().copied())?)
            }
            _ => None,
        };
    }
    let mut members = BudgetArray::filled(
        budget,
        fields.len(),
        RecordField {
            name: b"",
            value: FieldType::Bytes,
        },
        0,
    )?;
    for (((field, name), child), member) in fields
        .clone()
        .zip(children.as_slice())
        .zip(members.as_mut_slice())
    {
        let value = match field.shape() {
            Shape::Primitive(kind) => FieldType::Primitive(kind),
            Shape::FixedArray(kind) => FieldType::FixedArray(kind, field.dimensions()),
            Shape::Record => FieldType::Record(child.as_ref().unwrap()),
            Shape::Sequence => match field {
                RNTupleWriteField::Sequence {
                    element: RNTupleWriteField::Native(native),
                    ..
                } => FieldType::PrimitiveSequence(native.primitive, native.dimensions),
                _ => FieldType::Sequence(child.as_ref().unwrap()),
            },
            Shape::Bytes => FieldType::Bytes,
            Shape::Optional => FieldType::Optional(child.as_ref().unwrap()),
            Shape::Variant => FieldType::Variant(child.as_ref().unwrap()),
        };
        *member = RecordField { name, value };
    }
    let mut result = Schema::record(budget, name, members.as_slice())?;
    for (index, (field, _)) in fields.enumerate() {
        if let RNTupleWriteField::Sequence { element, .. } = field {
            let shape = element.shape();
            if matches!(
                shape,
                Shape::Sequence | Shape::Bytes | Shape::Optional | Shape::Variant
            ) {
                result.set_direct_element(index, shape);
            }
        }
    }
    Ok(result)
}

pub(super) fn input_rows<'a>(
    fields: impl ExactSizeIterator<Item = FieldHandle>,
    input: impl ExactSizeIterator<Item = RNTupleInput<'a>>,
) -> Result<usize, Error> {
    if fields.len() != input.len() {
        return Err(invalid("RNTuple append requires every declared field"));
    }
    let mut count = None;
    for (field, value) in fields.zip(input) {
        let current = field_rows(&field, value)?;
        if count.replace(current).is_some_and(|count| count != current) {
            return Err(invalid("RNTuple input fields must have the same row count"));
        }
    }
    count.ok_or_else(|| invalid("RNTuple record input requires members"))
}

fn field_rows(field: &FieldHandle, value: RNTupleInput<'_>) -> Result<usize, Error> {
    let bad = || invalid("RNTuple input shape, primitive or offsets differ from its declaration");
    match (field.shape(), value) {
        (Some(Shape::Primitive(kind)), RNTupleInput::Native(FieldValues::Scalar(slice)))
            if kind == slice.kind() =>
        {
            Ok(slice.len())
        }
        (
            Some(Shape::FixedArray(kind)),
            RNTupleInput::Native(FieldValues::FixedArray { dimensions, values }),
        ) if kind == values.kind() && field.dimensions() == Some(dimensions) => {
            let per_row = dimensions.iter().product();
            values
                .len()
                .is_multiple_of(per_row)
                .then(|| values.len() / per_row)
                .ok_or_else(bad)
        }
        (Some(Shape::Bytes), RNTupleInput::Bytes(values)) => Ok(values.len()),
        (Some(Shape::Record), RNTupleInput::Record(values)) => {
            input_rows(field.children().unwrap(), values.iter().copied())
        }
        (Some(Shape::Sequence), RNTupleInput::Sequence { offsets, elements }) => {
            let count = if let Some(primitive) = field.sequence_primitive() {
                let RNTupleInput::Native(values) = elements else {
                    return Err(bad());
                };
                let (axes, data) = values.parts();
                let per_row = axes.iter().product();
                if data.kind() != primitive
                    || field.inner_dimensions() != Some(axes)
                    || !data.len().is_multiple_of(per_row)
                {
                    return Err(bad());
                }
                data.len() / per_row
            } else {
                let mut children = field.children().unwrap();
                if children.len() == 1 {
                    field_rows(&children.next().unwrap(), *elements)?
                } else if let RNTupleInput::Record(values) = elements {
                    input_rows(children, values.iter().copied())?
                } else {
                    return Err(bad());
                }
            };
            if offsets.first() != Some(&0)
                || offsets.last() != Some(&count)
                || offsets.windows(2).any(|pair| pair[0] > pair[1])
            {
                return Err(bad());
            }
            Ok(offsets.len() - 1)
        }
        (Some(Shape::Optional), RNTupleInput::Optional { offsets, values }) => {
            let child = field.children().unwrap().next().unwrap();
            let count = field_rows(&child, *values)?;
            if offsets.first() != Some(&0)
                || offsets.last() != Some(&count)
                || offsets
                    .windows(2)
                    .any(|pair| pair[1].checked_sub(pair[0]).is_none_or(|n| n > 1))
            {
                return Err(bad());
            }
            Ok(offsets.len() - 1)
        }
        (
            Some(Shape::Variant),
            RNTupleInput::Variant {
                switches,
                alternatives,
            },
        ) => {
            let children = field.children().unwrap();
            let count = children.len();
            if count != alternatives.len() {
                return Err(bad());
            }
            let mut next = [0; MAX_VARIANT_CASES];
            for switch in switches {
                if let RNTupleVariantTag::Present { alternative, index } = *switch {
                    let slot = next[..count].get_mut(alternative).ok_or_else(bad)?;
                    if index != *slot {
                        return Err(invalid(
                            "RNTuple variant input indexes must follow case row order",
                        ));
                    }
                    *slot += 1;
                }
            }
            for ((child, &input), expected) in children.zip(alternatives).zip(next) {
                if field_rows(&child, input)? != expected {
                    return Err(invalid(
                        "RNTuple variant child count differs from its switches",
                    ));
                }
            }
            Ok(switches.len())
        }
        _ => Err(bad()),
    }
}

#[derive(Clone, Copy)]
enum InputColumn<'a> {
    Primitive(PrimitiveSlice<'a>),
    Index(&'a [usize]),
    Switch(&'a [RNTupleVariantTag]),
    StringIndex(&'a [&'a [u8]]),
    Char(&'a [&'a [u8]]),
}

impl InputColumn<'_> {
    fn count(self) -> u128 {
        match self {
            Self::Primitive(values) => values.len() as u128,
            Self::Index(offsets) => (offsets.len() - 1) as u128,
            Self::Switch(switches) => switches.len() as u128,
            Self::StringIndex(values) => values.len() as u128,
            Self::Char(values) => values.iter().map(|value| value.len() as u128).sum(),
        }
    }
}

fn visit_input<'a, E>(
    input: impl Iterator<Item = RNTupleInput<'a>>,
    span: Range<usize>,
    visit: &mut impl FnMut(InputColumn<'a>) -> Result<(), E>,
) -> Result<(), E> {
    for value in input {
        match value {
            RNTupleInput::Streamed(_) => {
                unreachable!("streamed input was rejected for composite output")
            }
            RNTupleInput::Native(values) => {
                let (axes, data) = values.parts();
                let per_row: usize = axes.iter().product();
                visit(InputColumn::Primitive(
                    data.range(span.start * per_row..span.end * per_row),
                ))?;
            }
            RNTupleInput::Bytes(rows) => {
                let selected = &rows[span.clone()];
                visit(InputColumn::StringIndex(selected))?;
                visit(InputColumn::Char(selected))?;
            }
            RNTupleInput::Record(fields) => {
                visit_input(fields.iter().copied(), span.clone(), visit)?
            }
            RNTupleInput::Sequence { offsets, elements }
            | RNTupleInput::Optional {
                offsets,
                values: elements,
            } => {
                let offsets = &offsets[span.start..=span.end];
                visit(InputColumn::Index(offsets))?;
                visit_input(
                    std::iter::once(*elements),
                    offsets[0]..*offsets.last().unwrap(),
                    visit,
                )?;
            }
            RNTupleInput::Variant {
                switches,
                alternatives,
            } => {
                let switches = &switches[span.clone()];
                visit(InputColumn::Switch(switches))?;
                let mut ranges = [(0, 0); MAX_VARIANT_CASES];
                for &switch in switches {
                    if let RNTupleVariantTag::Present { alternative, index } = switch {
                        let (start, end) = &mut ranges[alternative];
                        if *end == 0 {
                            *start = index;
                        }
                        *end = index + 1;
                    }
                }
                for (&input, (start, end)) in alternatives.iter().zip(ranges) {
                    visit_input(std::iter::once(input), start..end, visit)?;
                }
            }
        }
    }
    Ok(())
}

impl DatasetOutput {
    pub(super) fn append_composite<'a, W: Write + Seek>(
        &mut self,
        output: &mut Encoder<'_, Output<W>>,
        compression: &mut PageCompression,
        inputs: impl Iterator<Item = RNTupleInput<'a>> + Clone,
        count: usize,
    ) -> Result<(), Error> {
        let mut consumed = 0;
        while consumed < count {
            output
                .sink
                .check("encoding composite RNTuple columns", output.pos)?;
            let open = (self.entries - self.cluster_start) as usize;
            let take = (count - consumed).min(self.cluster_entries - open);
            let mut columns = self.columns.as_mut_slice().iter_mut().flatten();
            visit_input(inputs.clone(), consumed..consumed + take, &mut |values| {
                columns
                    .next()
                    .expect("bound input column")
                    .append_composite(output, compression, values)
            })?;
            consumed += take;
            self.entries += take as u64;
            if open + take == self.cluster_entries {
                self.seal_cluster(output, compression)?;
            }
        }
        Ok(())
    }

    pub(super) fn admit_composite<'a>(
        &mut self,
        input: impl Iterator<Item = RNTupleInput<'a>> + Clone,
        rows: usize,
        extent: ExtentBudget,
    ) -> Result<(), Error> {
        let columns = self.columns.as_slice();
        let mut required =
            BudgetArray::filled(&self.budget, columns.len(), 0usize, extent.position)?;
        let list_base = wire::page_list_size(columns.len(), 0) as u128;
        let mut page_lists = 0u128;
        let mut page_bytes = 0u128;
        let mut groups = 0;
        let mut start = 0;
        let open = (self.entries - self.cluster_start) as usize;
        let unsupported = |context| Error::new(ErrorKind::Unsupported, context, extent.position, 0);
        while start < rows {
            let end = start
                + (rows - start).min(self.cluster_entries - if start == 0 { open } else { 0 });
            let mut columns = columns.iter().enumerate();
            let mut cluster_pages = 0u128;
            visit_input(input.clone(), start..end, &mut |values| {
                let (i, column) = columns.next().unwrap();
                let column = column.as_ref().unwrap();
                let (existing, written) = if start == 0 {
                    (column.cluster_elements as u128, column.page_count as u128)
                } else {
                    (0, 0)
                };
                let elements = existing + values.count();
                let limit = column.limit as u128;
                let pages = elements.div_ceil(limit);
                let bits = column.encoding.bits() as u128;
                let full_page = (limit * bits).div_ceil(8);
                page_bytes += (pages - written) * (wire::BLOB_KEY + PAGE_CHECKSUM) as u128
                    + (elements / limit - written) * full_page
                    + ((elements % limit) * bits).div_ceil(8);
                cluster_pages += pages;
                let slots = usize::try_from(pages)
                    .map_err(|_| unsupported("RNTuple page locations exceed one blob"))?;
                required.as_mut_slice()[i] = required.as_slice()[i].max(slots);
                Ok(())
            })?;
            let list = list_base + cluster_pages * wire::PAGE_LOCATION_SIZE as u128;
            if list > wire::MAX_BLOB as u128 {
                return Err(unsupported("RNTuple page locations exceed one blob"));
            }
            page_lists += wire::BLOB_KEY as u128 + list;
            groups += 1;
            start = end;
        }
        let mut growth = BudgetArray::empty_slots(&self.budget, columns.len())?;
        for ((column, capacity), slot) in columns
            .iter()
            .flatten()
            .zip(required.as_slice())
            .zip(growth.as_mut_slice())
        {
            if *capacity > column.pages.as_slice().len() {
                let mut replacement = BudgetArray::filled(
                    &self.budget,
                    *capacity,
                    PageLocation::default(),
                    extent.position,
                )?;
                replacement.as_mut_slice()[..column.page_count]
                    .copy_from_slice(&column.pages.as_slice()[..column.page_count]);
                *slot = Some(replacement);
            }
        }
        drop(required);
        self.admit_extents(extent, page_bytes, page_lists, groups)?;
        for (column, replacement) in self
            .columns
            .as_mut_slice()
            .iter_mut()
            .flatten()
            .zip(growth.as_mut_slice())
        {
            if let Some(replacement) = replacement.take() {
                column.pages = replacement;
            }
        }
        Ok(())
    }
}

impl ColumnOutput {
    fn append_composite<W: Write + Seek>(
        &mut self,
        output: &mut Encoder<'_, Output<W>>,
        compression: &mut PageCompression,
        values: InputColumn<'_>,
    ) -> Result<(), Error> {
        match values {
            InputColumn::Primitive(mut values) => {
                let Encoding::Native(native) = self.encoding else {
                    unreachable!("bound native column");
                };
                while !values.is_empty() {
                    let count = values.len().min(self.limit - self.pending_elements);
                    native.pack(
                        self.pending.as_mut_slice(),
                        self.pending_elements,
                        values.range(0..count),
                    );
                    values = values.range(count..values.len());
                    self.count_composite(output, compression, count)?;
                }
            }
            InputColumn::Index(offsets) => {
                for pair in offsets.windows(2) {
                    self.append_index(output, compression, pair[1] - pair[0])?;
                }
            }
            InputColumn::Switch(switches) => {
                for &switch in switches {
                    let (index, tag) = match switch {
                        RNTupleVariantTag::Valueless => (0u64, 0u32),
                        RNTupleVariantTag::Present { alternative, .. } => {
                            let indexes = self
                                .switch_indexes
                                .as_mut()
                                .expect("switch column counters");
                            let next = &mut indexes.as_mut_slice()[alternative];
                            let index = *next;
                            *next += 1;
                            (index, (alternative + 1) as u32)
                        }
                    };
                    let from = self.pending_elements * 12;
                    let bytes = self.pending.as_mut_slice();
                    bytes[from..from + 8].copy_from_slice(&index.to_le_bytes());
                    bytes[from + 8..from + 12].copy_from_slice(&tag.to_le_bytes());
                    self.count_composite(output, compression, 1)?;
                }
            }
            InputColumn::StringIndex(values) => {
                for value in values {
                    self.append_index(output, compression, value.len())?;
                }
            }
            InputColumn::Char(values) => {
                for value in values {
                    self.append_bytes(output, compression, value)?;
                }
            }
        }
        Ok(())
    }

    fn append_index<W: Write + Seek>(
        &mut self,
        output: &mut Encoder<'_, Output<W>>,
        compression: &mut PageCompression,
        added: usize,
    ) -> Result<(), Error> {
        self.index_end += added as u64;
        let from = self.pending_elements * 8;
        self.pending.as_mut_slice()[from..from + 8].copy_from_slice(&self.index_end.to_le_bytes());
        self.count_composite(output, compression, 1)
    }

    fn count_composite<W: Write + Seek>(
        &mut self,
        output: &mut Encoder<'_, Output<W>>,
        compression: &mut PageCompression,
        count: usize,
    ) -> Result<(), Error> {
        self.pending_elements += count;
        self.cluster_elements += count as u64;
        if self.pending_elements == self.limit {
            self.seal(output, compression)?;
        }
        Ok(())
    }
}
