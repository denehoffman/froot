// SplitMix64 with a fixed stream for the bounded generated corpora.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }
}

use froot::{Error, EventBatch, EventMapping, FieldHandle};

pub struct I32Mapping;

impl EventMapping for I32Mapping {
    type Binding = FieldHandle;
    type Columns<'batch> = &'batch [i32];
    type View<'batch> = i32;

    fn bind(field: &FieldHandle) -> Result<FieldHandle, Error> {
        Ok(field.clone())
    }

    fn bind_batch<'batch>(
        field: &FieldHandle,
        batch: &'batch EventBatch,
    ) -> Result<&'batch [i32], Error> {
        batch.column(field)?.as_i32()
    }

    fn view<'batch>(columns: &Self::Columns<'batch>, row: usize) -> Self::View<'batch> {
        columns[row]
    }
}
