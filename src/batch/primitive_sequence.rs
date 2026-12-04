use crate::primitive::PrimitiveColumn;
use crate::resources::BudgetArray;
use crate::{Error, ErrorKind, PrimitiveSlice};

pub(super) struct PrimitiveSequenceStorage {
    pub offsets: BudgetArray<usize>,
    pub values: PrimitiveColumn,
}

impl PrimitiveSequenceStorage {
    pub fn view<'a>(&'a self, dimensions: &'a [usize]) -> PrimitiveSequenceColumns<'a> {
        PrimitiveSequenceColumns {
            offsets: self.offsets.as_slice(),
            values: self.values.view(),
            dimensions,
            elements_per_item: dimensions.iter().product(),
        }
    }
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
