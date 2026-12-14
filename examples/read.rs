//! Read a tree and a histogram from the small ROOT 6.24.04 fixture.
use froot::objects::TH1D;

fn main() -> Result<(), froot::Error> {
    let input = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/ttree_legacy/native624.root"
    ))?;
    let events = input.tree("events")?;
    for weight in events.branch::<f64>("Weight")? {
        println!("weight = {}", weight?);
    }

    let histogram = input.object::<TH1D>("polarization")?;
    for (range, value) in histogram.edges().windows(2).zip(histogram.bins()) {
        println!("{} to {} = {value}", range[0], range[1]);
    }
    Ok(())
}
