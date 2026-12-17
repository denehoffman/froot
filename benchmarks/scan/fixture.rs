use froot::{
    FieldValues, MultiFileWriter, PrimitiveSlice, PrimitiveType, RNTupleFieldTarget,
    RNTupleWriteOptions, RNTupleWriter, WriteCompression, WriteOptions,
};
use std::io::Cursor;

pub const BUDGET: u64 = 64 << 20;

#[derive(Clone, Copy, Debug)]
pub enum Dataset {
    TTree,
    RNTuple,
}

pub fn fixture(
    dataset: Dataset,
    x: &[i32],
    y: &[i32],
    width: usize,
    unit: usize,
    compression: WriteCompression,
) -> Vec<u8> {
    let mut fields = vec![("x".to_owned(), PrimitiveType::I32)];
    fields.extend((2..width).map(|i| (format!("aux_{i}"), PrimitiveType::I32)));
    fields.push(("y".to_owned(), PrimitiveType::I32));
    let mut columns = vec![PrimitiveSlice::I32(x); width - 1];
    columns.push(PrimitiveSlice::I32(y));
    let sink = Cursor::new(Vec::new());
    match dataset {
        Dataset::TTree => {
            let options = WriteOptions::new(BUDGET, unit)
                .unwrap()
                .with_compression(compression);
            let mut writer = MultiFileWriter::new(sink, options).unwrap();
            let tree = writer
                .add_scalar_columns_tree(&writer.root(), b"events", &fields)
                .unwrap();
            writer.append_scalar_columns(&tree, &columns).unwrap();
            writer.finish().unwrap().destination.into_inner()
        }
        Dataset::RNTuple => {
            let options = RNTupleWriteOptions::new(BUDGET, unit, 65_536)
                .unwrap()
                .with_compression(compression);
            let targets: Vec<_> = fields
                .iter()
                .map(|(name, primitive)| RNTupleFieldTarget {
                    name: name.as_bytes(),
                    primitive: *primitive,
                    dimensions: &[],
                })
                .collect();
            let mut writer = RNTupleWriter::new_native(sink, b"events", &targets, options).unwrap();
            let values: Vec<_> = columns.into_iter().map(FieldValues::Scalar).collect();
            writer.append_fields(&values).unwrap();
            writer.finish().unwrap().destination.into_inner()
        }
    }
}

pub fn samples() -> usize {
    let samples: usize = std::env::var("FROOT_SAMPLES")
        .map(|s| s.parse().expect("expected a positive sample count"))
        .unwrap_or(if cfg!(debug_assertions) { 1 } else { 7 });
    assert!(
        samples > 0 && samples % 2 == 1,
        "use an odd, positive sample count"
    );
    samples
}
