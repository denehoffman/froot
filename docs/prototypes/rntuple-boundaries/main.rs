mod attributes;
mod native;
mod shared;
mod stream;
use shared::Result;
fn main() -> Result<()> {
    println!(
        "THROWAWAY RNTuple boundary evidence: ROOT producer/oracles + exported descriptors/unpacked arrays + bounded stored bodies + Rust adapters; no full engine, hard-memory bound, or performance claim"
    );
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 2 {
        return Err("usage: probe scratch_directory".into());
    }
    let directory = std::path::Path::new(&args[1]);
    native::walkthrough(&directory.join("native.tsv"))?;
    stream::walkthrough(directory)?;
    attributes::walkthrough(&directory.join("attributes.tsv"))?;
    Ok(())
}
