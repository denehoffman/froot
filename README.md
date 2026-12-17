# froot

Read and write CERN ROOT files from Rust without installing ROOT. Iterate over
TTrees and RNTuples, skim selected events into new files, and work with
histograms, profiles and graphs in nested directories.

[User guide](docs/book/guide/README.md) · [Specialist reference](docs/book/reference/README.md) · [Changelog](CHANGELOG.md)

## Installation

Once 0.1.0 is published, add froot to your `Cargo.toml`.

```toml
[dependencies]
froot = "0.1"
```

To use a local checkout, replace that line with `froot = { path = "../froot" }`.
Rust 1.88 or later is required. The default build supports zlib, LZ4, Zstandard
and XZ and needs a C toolchain. For pure Rust zlib and LZ4, use
`default-features = false, features = ["zlib", "lz4"]`.
[Build options](docs/book/guide/README.md#installation)

## Quick example

Keep events with energy above 10. The output tree takes its branch names
and types from the input. `lazy_rows()` lets the cut read just `energy`.
`append` requests the remaining branches for each accepted event.

```rust,no_run
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let input = froot::open("run.root")?;
    let events = input.tree("events")?;
    let mut output = froot::create("selected.root")?;
    let mut selected = output.create_tree("events", events.schema())?;

    for row in events.lazy_rows()? {
        let row = row?;
        if row.get::<f64>("energy")? > 10.0 {
            selected.append(&row)?;
        }
    }

    output.finish()?;
    Ok(())
}
```

For a single branch, iterate over `events.branch::<f64>("energy")?` or call
`batches()` for slices. RNTuples use `field::<T>(name)`. For one row per
candidate in a counted array, see [grouped iteration](docs/book/guide/iteration.md#read-ttree-fields-on-demand).

## Compatibility

Support depends on the stored class version and layout. Skims write new
files. In-place updates, arbitrary C++ streamer execution and some split
classes are outside the 0.1 scope. See the [supported layouts and limits](docs/book/reference/README.md#compatibility-and-evidence).

## Development

Run `cargo test --locked` and `cargo doc --no-deps --open` from the checkout.
Try `cargo run --example read` or `cargo run --example skim -- selected.root`
with a new output path. [Developer notes](docs/development.md) cover the
mdBook guide, portable builds and independent readback with CERN ROOT.

## License

Choose either the [MIT License](LICENSE-MIT) or the
[Apache License, Version 2.0](LICENSE-APACHE).

## AI use

Codex wrote most of froot’s implementation and documentation.
