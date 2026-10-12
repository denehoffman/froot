//! THROWAWAY standalone pipeline feasibility probe; never part of Cargo froot.
mod account;
mod model;
mod wire;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!(
        "THROWAWAY: synthetic reader, modeled scheduling, actual fixed-profile Rust basket/index output; no generic ROOT encoder or performance claim"
    );
    model::reader_walkthrough()?;
    model::sharing_walkthrough()?;
    model::scheduler_walkthrough()?;
    let args: Vec<_> = std::env::args().collect();
    if args.len() != 4 {
        return Err("usage: probe bootstrap.root annotation.offsets output_directory".into());
    }
    wire::walkthrough(
        std::path::Path::new(&args[1]),
        std::path::Path::new(&args[2]),
        std::path::Path::new(&args[3]),
    )?;
    Ok(())
}
