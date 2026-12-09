# froot

froot reads and writes CERN ROOT files from Rust. Open a TTree or RNTuple,
select the fields you need, and process them in batches. Write new ROOT files
that C++ ROOT can reopen. The library runs without a CERN ROOT installation.

See the [user guide](docs/guide/README.md) for common workflows and the
[specialist reference](docs/reference/README.md) for supported layouts,
custom codecs, and I/O guarantees. [Documentation index](docs/README.md)

## Installation

Add froot as a Cargo dependency from a checkout.

```toml
[dependencies]
froot = { path = "../froot" }
```

Rust 1.88 or later is required. The verified platform is x86-64 GNU/Linux.
The default features enable all four supported read codecs. The bundled
Zstandard and XZ builds need a native C toolchain.
[Git dependencies, codec features, and source packaging](docs/guide/README.md#installation)

## Quick example

Write three integers to a TTree in memory, then reopen it and read the
`value` column as an `i32` slice.

```rust
use froot::{io::MemorySource, FileWriter, ReadOptions, RootFile, WriteOptions};
use std::io::Cursor;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut writer = FileWriter::new(
        Cursor::new(Vec::new()),
        b"events",
        b"value",
        WriteOptions::new(1 << 20, 128)?,
    )
    .map_err(|failure| failure.error)?;
    writer.append(&[10, 20, 30])?;
    let finished = writer.finish().map_err(|failure| failure.error)?;

    let source = MemorySource::new(finished.destination.into_inner());
    let file = RootFile::from_source(source, ReadOptions::with_budget(1 << 20)?)?;
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events")?.ok_or("missing tree")?;
    let tree = file.open_tree(&key)?;
    let field = tree.schema().field_named(b"value")?.ok_or("missing field")?;
    let plan = tree.prepare(&field)?;
    let mut reader = plan.reader(0..tree.entries(), 128, 4096)?;

    for batch in reader.batches() {
        println!("{:?}", batch?.column(&field)?.as_i32()?);
    }
    Ok(())
}
```

For a file on disk, start with `RootFile::open`.
[Reading guide](docs/guide/reading.md) · [Writing guide](docs/guide/writing.md)

## Development

Run `cargo test --locked` for the Rust tests and `cargo doc --no-deps --open`
for the API reference. Use `nix develop` for the pinned development shell
with ROOT 6.40.04 for fixture generation and independent readback.
[Developer notes](docs/development.md)

## AI use

Codex wrote most of froot’s implementation and documentation.
