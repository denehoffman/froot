use laddu_data::{
    RealVec4,
    columns::{Column, ColumnDType},
    data::EventBatch,
    io::{EventSink, WritePlan, root::RootSink},
    schema::{Precision, Schema},
};
use std::sync::Arc;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).expect("output file");
    let schema = Arc::new(
        Schema::new(["p"], ["mass"], true)?.with_columns([("event_id", ColumnDType::U64)])?,
    );
    let momenta = (0..12)
        .map(|entry| RealVec4 {
            e: f64::from(entry) + 0.5,
            px: 0.0,
            py: -1.0,
            pz: 2.0,
        })
        .collect();
    let masses = (0..12).map(|entry| f64::from(entry) + 0.25).collect();
    let weights = (0..12).map(|entry| f64::from(entry) - 0.125).collect();
    let ids = (0..12).map(|entry| (1u64 << 63) + entry).collect();
    let batch = EventBatch::new_with_columns(
        Arc::clone(&schema),
        vec![momenta],
        vec![masses],
        vec![Column::U64(ids)],
        Some(weights),
    )?;
    let mut sink = RootSink::builder(std::path::PathBuf::from(path))
        .tree("events")
        .precision(Precision::F32)
        .build();
    sink.begin(schema, WritePlan::default())?;
    sink.write_batch(&batch)?;
    sink.finish()?;
    Ok(())
}
