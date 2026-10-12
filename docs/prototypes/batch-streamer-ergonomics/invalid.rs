//! THROWAWAY compiler experiments. Compile one --cfg choice at a time.
use ergonomic_model::*;
use std::sync::Arc;

#[cfg(view_outlives_batch)]
fn main() {
    let dangling = {
        let schema = Arc::new(Schema::new(vec![Field::new(&[b"fE"], Kind::F64)]));
        let mut projection = Projection::new(schema.clone());
        let energy = projection.select(schema.field(&[b"fE"]).unwrap()).unwrap();
        let batch = projection
            .prepare()
            .synthetic_batch(0, 1, vec![Column::F64(vec![10.].into())])
            .unwrap();
        &batch.f64(energy).unwrap()[0]
    };
    println!("{dangling}");
}

#[cfg(mutate_live_slice)]
fn main() {
    let schema = Arc::new(Schema::new(vec![Field::new(&[b"fE"], Kind::F64)]));
    let mut projection = Projection::new(schema.clone());
    let energy = projection.select(schema.field(&[b"fE"]).unwrap()).unwrap();
    let batch = projection
        .prepare()
        .synthetic_batch(0, 1, vec![Column::F64(vec![10.].into())])
        .unwrap();
    batch.f64(energy).unwrap()[0] = 999.;
}
