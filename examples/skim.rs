//! Run with `cargo run --example skim -- selected.root` from a checkout.
//! The output path must be new.
use std::{error::Error, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or("usage: cargo run --example skim -- OUTPUT.root")?;
    let input = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/ttree_projection/events.root"
    ))?;
    let events = input.tree("events")?;
    let mut output = froot::create(&path)?;
    let mut selected = output.create_tree("events", events.schema())?;
    for row in events.lazy_rows()? {
        let row = row?;
        if row.get::<f64>("y")? > 1024.0 {
            selected.append(&row)?;
        }
    }
    output.finish()?;

    let copy = froot::open(path)?;
    println!(
        "Kept {} of {} entries",
        copy.tree("events")?.entries(),
        events.entries()
    );
    Ok(())
}
