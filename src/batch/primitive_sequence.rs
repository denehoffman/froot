use crate::primitive::PrimitiveColumn;
use crate::resources::BudgetArray;
use crate::{Error, ErrorKind, PrimitiveSlice};

pub(crate) struct PrimitiveSequenceStorage {
    offsets: BudgetArray<usize>,
    values: PrimitiveColumn,
    used: usize,
    elements: usize,
}

impl PrimitiveSequenceStorage {
    pub fn from_parts(
        offsets: BudgetArray<usize>,
        values: PrimitiveColumn,
        elements: usize,
    ) -> Self {
        let used = values.view().len();
        Self {
            offsets,
            values,
            used,
            elements,
        }
    }

    pub fn new(
        budget: &crate::MemoryBudget,
        kind: crate::PrimitiveType,
        elements: usize,
        rows: usize,
    ) -> Result<Self, Error> {
        let offsets =
            BudgetArray::filled(budget, rows.checked_add(1).ok_or_else(extent_error)?, 0, 0)?;
        Ok(Self::from_parts(
            offsets,
            PrimitiveColumn::new(budget, kind, 0)?,
            elements,
        ))
    }

    fn append(
        &mut self,
        row: usize,
        scalars: usize,
        write: impl FnOnce(&mut PrimitiveColumn, usize) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if self.offsets.as_slice()[row] * self.elements != self.used
            || !scalars.is_multiple_of(self.elements)
        {
            return Err(extent_error());
        }
        let end = self.used.checked_add(scalars).ok_or_else(extent_error)?;
        let capacity = self.values.view().len();
        if end > capacity {
            let budget = self.offsets.budget();
            let kind = self.values.view().kind();
            let grow = end.max(capacity.saturating_mul(2));
            let new = PrimitiveColumn::new(budget, kind, grow).or_else(|error| {
                if error.kind == ErrorKind::ResourceLimit && grow > end {
                    PrimitiveColumn::new(budget, kind, end)
                } else {
                    Err(error)
                }
            })?;
            let mut new = new;
            new.copy_at(0, self.values.range(0..self.used));
            self.values = new;
        }
        write(&mut self.values, self.used)?;
        self.used = end;
        self.offsets.as_mut_slice()[row + 1] = end / self.elements;
        Ok(())
    }

    pub fn append_native(&mut self, row: usize, values: PrimitiveSlice<'_>) -> Result<(), Error> {
        if values.kind() != self.values.view().kind() {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "primitive sequence type mismatch",
            ));
        }
        self.append(row, values.len(), |column, start| {
            column.copy_at(start, values);
            Ok(())
        })
    }

    pub fn append_wire(&mut self, row: usize, bytes: &[u8]) -> Result<(), Error> {
        let kind = self.values.view().kind();
        if !bytes.len().is_multiple_of(kind.width()) {
            return Err(Error::codec(
                ErrorKind::Malformed,
                "primitive sequence byte width",
            ));
        }
        self.append(row, bytes.len() / kind.width(), |column, start| {
            for (i, bytes) in bytes.chunks_exact(kind.width()).enumerate() {
                let value = crate::ScalarValue::from_wire(kind, bytes).map_err(|mut error| {
                    error.set_element_index(i);
                    error
                })?;
                column.set(start + i, value);
            }
            Ok(())
        })
    }

    pub fn validate_row(&self, row: usize) -> Result<(), Error> {
        let offsets = self.offsets.as_slice();
        if offsets[row] > offsets[row + 1] || offsets[row + 1] > self.used / self.elements {
            return Err(extent_error());
        }
        Ok(())
    }

    pub fn view<'a>(&'a self, dimensions: &'a [usize]) -> PrimitiveSequenceColumns<'a> {
        PrimitiveSequenceColumns {
            offsets: self.offsets.as_slice(),
            values: self.values.range(0..self.used),
            dimensions,
            elements_per_item: self.elements,
        }
    }
}

fn extent_error() -> Error {
    Error::codec(
        ErrorKind::InvalidRequest,
        "invalid primitive sequence extent or row order",
    )
}

/// Native sequence columns with offsets in logical elements. Each logical
/// element is a scalar or an array with the declared fixed inner dimensions.
#[derive(Clone, Copy, Debug)]
pub struct PrimitiveSequenceColumns<'a> {
    offsets: &'a [usize],
    values: PrimitiveSlice<'a>,
    dimensions: &'a [usize],
    elements_per_item: usize,
}

impl<'a> PrimitiveSequenceColumns<'a> {
    pub fn len(&self) -> usize {
        self.offsets.len() - 1
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn offsets(&self) -> &'a [usize] {
        self.offsets
    }
    pub fn inner_dimensions(&self) -> &'a [usize] {
        self.dimensions
    }
    pub fn values(&self) -> PrimitiveSlice<'a> {
        self.values
    }

    pub fn row(&self, row: usize) -> Result<PrimitiveSequenceView<'a>, Error> {
        if row >= self.len() {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "primitive sequence row out of bounds",
            ));
        }
        let start = self.offsets[row] * self.elements_per_item;
        let stop = self.offsets[row + 1] * self.elements_per_item;
        Ok(PrimitiveSequenceView {
            values: self.values.range(start..stop),
            dimensions: self.dimensions,
            elements_per_item: self.elements_per_item,
        })
    }
}

/// One entry's borrowed sequence. Its values are flattened in row-major order.
#[derive(Clone, Copy, Debug)]
pub struct PrimitiveSequenceView<'a> {
    values: PrimitiveSlice<'a>,
    dimensions: &'a [usize],
    elements_per_item: usize,
}

impl<'a> PrimitiveSequenceView<'a> {
    pub fn len(&self) -> usize {
        self.values.len() / self.elements_per_item
    }
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
    pub fn inner_dimensions(&self) -> &'a [usize] {
        self.dimensions
    }
    pub fn values(&self) -> PrimitiveSlice<'a> {
        self.values
    }
    pub fn element(&self, index: usize) -> Option<PrimitiveSlice<'a>> {
        (index < self.len()).then(|| {
            self.values
                .range(index * self.elements_per_item..(index + 1) * self.elements_per_item)
        })
    }
}
