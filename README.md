# froot

froot reads and writes CERN ROOT files from Rust. Iterate over TTree and
RNTuple entries or batches, skim datasets into new files, and read and
write named objects such as histograms. The library runs without a CERN
ROOT installation.

See the [user guide](docs/book/guide/README.md) for common workflows and the
[specialist reference](docs/book/reference/README.md) for supported layouts,
custom codecs, and I/O guarantees. [Documentation index](docs/README.md)

## Installation

Add froot as a Cargo dependency from a checkout.

```toml
[dependencies]
froot = { path = "../froot" }
```

Rust 1.88 or later is required. Local file I/O supports Linux, macOS, and
Windows. The release qualification corpus was run on x86-64 GNU/Linux.
The default features enable all four codecs. The bundled libdeflate,
Zstandard and XZ builds need a native C toolchain. For a pure Rust build
with zlib and LZ4, use `default-features = false, features = ["zlib", "lz4"]`.
[Git dependencies, codec features, and source packaging](docs/book/guide/README.md#installation)

## Quick example

Keep entries from a TTree whose `energy` branch exceeds a cut. The new
tree gets its branch names and types from the input schema.

```rust,no_run
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let input = froot::open("run.root")?;
    let events = input.tree("events")?;
    let mut output = froot::create("selected.root")?;
    let mut selected = output.create_tree("events", events.schema())?;

    for row in events.rows()? {
        let row = row?;
        if row.get::<f64>("energy")? > 10.0 {
            selected.append(&row)?;
        }
    }

    output.finish()?;
    Ok(())
}
```

For a single branch, iterate directly over `events.branch::<f64>("energy")?`
or call `batches()` for slices. RNTuple uses `field::<T>(name)` for the
same operations. [Iteration guide](docs/book/guide/iteration.md) · [Writing guide](docs/book/guide/writing.md)

Try [reading an existing fixture](examples/read.rs) with `cargo run --example read`
or [skim a tree](examples/skim.rs) with `cargo run --example skim -- selected.root`.
The skim writes to a new path and reopens it to report the entry count.

## Development

Run `cargo test --locked` for the Rust tests and `cargo doc --no-deps --open`
for the API reference. Use `nix develop` for the pinned development shell
with ROOT 6.40.04 for fixture generation and independent readback.
[Contributor map](docs/development.md#where-to-make-a-change) · [Developer notes](docs/development.md)

## AI use

Codex wrote most of froot’s implementation and documentation.
