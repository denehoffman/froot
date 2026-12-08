use super::choice::{CaseSlot, ChoiceStorage};
use super::variable::VariableColumn;
use super::{MemoryBudget, RecordStorage, Schema};
use crate::{
    Error, ErrorKind, batch::primitive_sequence::PrimitiveSequenceStorage,
    primitive::PrimitiveColumn, resources::BudgetArray,
};

type Parts<'a> = [Option<&'a RecordStorage>];

fn overflow() -> Error {
    Error::codec(ErrorKind::ResourceLimit, "combined RNTuple batch extent")
}

impl RecordStorage {
    /// Join already validated parts built from the same output schema.
    pub(crate) fn concatenate(schema: &Schema, parts: &Parts<'_>) -> Result<Self, Error> {
        join(schema, 0, parts)
    }
}

fn join(schema: &Schema, node: usize, parts: &Parts<'_>) -> Result<RecordStorage, Error> {
    let first = *parts
        .iter()
        .flatten()
        .next()
        .expect("nonempty record parts");
    let budget = first.columns.budget();
    let rows = parts
        .iter()
        .flatten()
        .try_fold(0usize, |total, part| total.checked_add(part.rows))
        .ok_or_else(overflow)?;
    let mut output =
        RecordStorage::new_active(budget, schema, node, rows, |field| first.has_field(field))?;
    for (field, column) in first.columns.as_slice().iter().enumerate() {
        if column.slot.is_none() {
            continue;
        }
        let (mut at, target) = output.primitive_output(field);
        for part in parts.iter().flatten() {
            let values = part.primitive_column(field);
            target.copy_at(at, values);
            at += values.len();
        }
    }
    output.assigned = None;
    if let Some(validity) = output.validity_mut() {
        let mut at = 0;
        for part in parts.iter().flatten() {
            let values = part.validity().expect("same record validity").as_slice();
            validity.as_mut_slice()[at..at + values.len()].copy_from_slice(values);
            at += values.len();
        }
    }
    for (field, variable) in first.variables().iter().enumerate() {
        if let Some(variable) = variable {
            join_variable(schema, field, parts, variable, &mut output, budget)?;
        }
    }
    Ok(output)
}

fn offsets<'a>(
    budget: &MemoryBudget,
    rows: usize,
    parts: impl Iterator<Item = &'a [usize]>,
) -> Result<BudgetArray<usize>, Error> {
    let mut combined =
        BudgetArray::filled(budget, rows.checked_add(1).ok_or_else(overflow)?, 0usize, 0)?;
    let mut row = 0;
    for part in parts {
        let base = combined.as_slice()[row];
        for &offset in &part[1..] {
            row += 1;
            combined.as_mut_slice()[row] = base.checked_add(offset).ok_or_else(overflow)?;
        }
    }
    Ok(combined)
}

fn join_variable(
    schema: &Schema,
    field: usize,
    parts: &Parts<'_>,
    first: &VariableColumn,
    output: &mut RecordStorage,
    budget: &MemoryBudget,
) -> Result<(), Error> {
    let rows = output.rows;
    let columns = || {
        parts.iter().flatten().map(|part| {
            part.variables()[field]
                .as_ref()
                .expect("same variable field")
        })
    };
    match first {
        VariableColumn::Bytes { .. } => {
            let byte_parts = || {
                columns().map(|column| match column {
                    VariableColumn::Bytes {
                        offsets,
                        bytes,
                        used,
                    } => (offsets.as_slice(), &bytes.as_slice()[..*used]),
                    _ => unreachable!("same byte column"),
                })
            };
            let offsets = offsets(budget, rows, byte_parts().map(|(offsets, _)| offsets))?;
            let used = offsets.as_slice()[rows];
            let mut bytes = budget.allocate_buffer(used)?;
            let mut at = 0;
            for (_, data) in byte_parts() {
                bytes.as_mut_slice()[at..at + data.len()].copy_from_slice(data);
                at += data.len();
            }
            output.variables_mut()[field] = Some(VariableColumn::Bytes {
                offsets,
                bytes,
                used,
            });
        }
        VariableColumn::PrimitiveSequence(_) => {
            let (kind, width) = schema
                .seq_storage(field)
                .expect("known primitive sequence extent");
            let seq_parts = || {
                columns().map(|column| match column {
                    VariableColumn::PrimitiveSequence(values) => values.view(&[]),
                    _ => unreachable!("same primitive sequence"),
                })
            };
            let offsets = offsets(budget, rows, seq_parts().map(|part| part.offsets()))?;
            let size = offsets.as_slice()[rows]
                .checked_mul(width)
                .ok_or_else(overflow)?;
            let mut values = PrimitiveColumn::new(budget, kind, size)?;
            let mut at = 0;
            for part in seq_parts() {
                values.copy_at(at, part.values());
                at += part.values().len();
            }
            output.variables_mut()[field] = Some(VariableColumn::PrimitiveSequence(
                PrimitiveSequenceStorage::from_parts(offsets, values, width),
            ));
        }
        VariableColumn::Sequence { node, source, .. } => {
            let seq_parts = || {
                columns().map(|column| match column {
                    VariableColumn::Sequence {
                        offsets, elements, ..
                    } => (offsets.as_slice(), elements.as_ref()),
                    _ => unreachable!("same sequence column"),
                })
            };
            let offsets = offsets(budget, rows, seq_parts().map(|(offsets, _)| offsets))?;
            let mut children = BudgetArray::filled(budget, parts.len(), None, 0)?;
            for (target, child) in children.as_mut_slice().iter_mut().zip(seq_parts()) {
                *target = Some(child.1);
            }
            let child = join(schema, *node, children.as_slice())?;
            let Some(VariableColumn::Sequence {
                offsets: target,
                elements,
                source: target_source,
                ..
            }) = &mut output.variables_mut()[field]
            else {
                unreachable!("same output sequence column");
            };
            *target = offsets;
            **elements = child;
            *target_source = source.clone();
        }
        VariableColumn::Choice(first) => {
            let choices = || {
                columns().map(|column| match column {
                    VariableColumn::Choice(choice) => choice,
                    _ => unreachable!("same choice column"),
                })
            };
            let choice = join_choices(
                schema,
                rows,
                choices(),
                first.cases.as_slice().len(),
                budget,
            )?;
            output.variables_mut()[field] = Some(VariableColumn::Choice(choice));
        }
    }
    Ok(())
}

fn join_choices<'a>(
    schema: &Schema,
    rows: usize,
    parts: impl Iterator<Item = &'a ChoiceStorage> + Clone,
    case_count: usize,
    budget: &MemoryBudget,
) -> Result<ChoiceStorage, Error> {
    let mut cases = BudgetArray::empty_slots(budget, case_count)?;
    let mut slots = BudgetArray::filled(budget, rows, CaseSlot::default(), 0)?;
    let mut bases = BudgetArray::filled(budget, case_count, 0usize, 0)?;
    let mut row = 0;
    for part in parts.clone() {
        for &slot in part.slots.as_slice() {
            if slot.tag != 0 {
                let base = bases.as_slice()[usize::from(slot.tag - 1)];
                slots.as_mut_slice()[row] =
                    CaseSlot::present(slot.tag, base.checked_add(slot.index).ok_or_else(overflow)?);
            }
            row += 1;
        }
        for (base, case) in bases.as_mut_slice().iter_mut().zip(part.cases.as_slice()) {
            if let Some(case) = case {
                *base = base.checked_add(case.rows).ok_or_else(overflow)?;
            }
        }
    }
    let mut children = BudgetArray::filled(budget, parts.clone().count(), None, 0)?;
    for (index, target) in cases.as_mut_slice().iter_mut().enumerate() {
        if bases.as_slice()[index] != 0 {
            for (child, part) in children.as_mut_slice().iter_mut().zip(parts.clone()) {
                *child = part.cases.as_slice()[index].as_ref();
            }
            *target = Some(join(schema, 0, children.as_slice())?);
        }
    }
    Ok(ChoiceStorage { cases, slots })
}
