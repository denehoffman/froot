use super::{RecordStorage, RecordView, backing_index, invalid};
use crate::{Column, Error, FieldHandle, Fields, Schema, Shape, resources::BudgetArray};

#[derive(Clone, Copy, Default)]
pub(crate) struct CaseSlot {
    pub(super) tag: u8,
    pub(super) index: usize,
}

impl CaseSlot {
    pub(crate) fn present(tag: u8, index: usize) -> Self {
        debug_assert!(tag > 0);
        Self { tag, index }
    }
}

pub(crate) struct ChoiceStorage {
    pub(crate) slots: BudgetArray<CaseSlot>,
    pub(crate) cases: BudgetArray<Option<RecordStorage>>,
}

impl ChoiceStorage {
    pub(super) fn validate_row(&self, row: usize) -> Result<(), Error> {
        let slot = self.slots.as_slice()[row];
        if slot.tag == 0 {
            return Ok(());
        }
        let child = self
            .cases
            .as_slice()
            .get(usize::from(slot.tag - 1))
            .and_then(Option::as_ref)
            .filter(|child| slot.index < child.rows)
            .ok_or_else(|| invalid("invalid alternative or optional child index"))?;
        child.validate_row(slot.index)
    }

    pub(super) fn finish(&mut self) -> Result<(), Error> {
        for child in self.cases.as_mut_slice().iter_mut().flatten() {
            super::validate(child)?;
        }
        Ok(())
    }
}

/// One optional or variant row. A present value addresses a row within its
/// compact alternative column.
pub enum ChoiceValue<'a> {
    Absent,
    Valueless,
    Present {
        alternative: usize,
        index: usize,
        column: Column<'a>,
    },
}

/// Immutable choice rows, with separate columns for each alternative.
#[derive(Clone, Copy)]
pub struct ChoiceColumns<'a> {
    pub(super) schema: &'a Schema,
    pub(super) values: &'a ChoiceStorage,
    pub(super) node: usize,
    pub(super) offset: isize,
    pub(super) shape: Shape,
}

impl<'a> ChoiceColumns<'a> {
    pub fn len(&self) -> usize {
        self.values.slots.as_slice().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Declared cases in storage tag order. Public case indexes start at zero.
    pub fn alternatives(&self) -> Fields {
        self.schema.fields_for(self.node)
    }

    pub(crate) fn case_column(&self, case: usize) -> Result<Option<Column<'a>>, Error> {
        let field = self
            .alternatives()
            .nth(case)
            .ok_or_else(|| invalid("unknown choice case"))?;
        self.values.cases.as_slice()[case]
            .as_ref()
            .map(|storage| Column::from_record(self.schema, storage, &field, self.offset))
            .transpose()
    }

    pub fn row(&self, row: usize) -> Result<ChoiceValue<'a>, Error> {
        let slot = self
            .values
            .slots
            .as_slice()
            .get(row)
            .ok_or_else(|| invalid("choice row out of bounds"))?;
        if slot.tag == 0 {
            return Ok(match self.shape {
                Shape::Optional => ChoiceValue::Absent,
                Shape::Variant => ChoiceValue::Valueless,
                _ => unreachable!("choice shape"),
            });
        }
        let case = usize::from(slot.tag - 1);
        let field = self.alternatives().nth(case).expect("validated tag");
        let child = self.values.cases.as_slice()[case]
            .as_ref()
            .expect("validated case storage");
        Ok(ChoiceValue::Present {
            alternative: case,
            index: slot.index,
            column: Column::from_record(self.schema, child, &field, self.offset)?,
        })
    }
}

impl<'a> RecordView<'a> {
    pub fn choice(&self, field: &FieldHandle) -> Result<ChoiceValue<'a>, Error> {
        self.check(field)?;
        super::variable::choice(
            self.schema,
            self.storage,
            field,
            backing_index(field.index, self.field_offset),
            self.field_offset,
        )?
        .row(self.row)
    }
}
