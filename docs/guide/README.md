# User guide

froot works with finalized ROOT files and writes new TTree and embedded
RNTuple datasets. Use the [README example](../../README.md#quick-example)
for a complete in-memory round trip.

## Installation

Build with Rust 1.88 or later. The qualified target is
`x86_64-unknown-linux-gnu`. Use a Cargo path dependency for a local
checkout or a Git dependency if your Cargo environment has access to the
repository.

```toml
[dependencies]
froot = { path = "../froot" }
```

```toml
[dependencies]
froot = { git = "ssh://git@github.com/denehoffman/froot.git", branch = "development" }
```

Use a `rev` in place of `branch` to pin a Git commit. From the froot
checkout, `cargo build --locked --release` builds the library.
On a clean checkout, `cargo package --locked` creates and verifies a
source archive under `target/package/`. Use `cargo package --list`
to inspect its contents.

### Codec features

| Feature | Read | Write |
| --- | --- | --- |
| Raw, always available | Yes | Yes |
| `zlib` | Yes | Yes |
| `lz4` | Yes | No |
| `zstd` | Yes | No |
| `lzma` (ROOT's XZ blocks) | Yes | No |

Cargo enables all four codec features by default. To build with raw and
zlib support, use `default-features = false, features = ["zlib"]` in the
dependency specification. With all codec features disabled, reading a
compressed payload that needs one of them returns an unsupported error.
The bundled Zstandard and XZ libraries require a native C toolchain on the
qualified platform. [Codec build profiles](../../tests/fixtures/codec_profiles/README.md)

### Nix

Run `nix build` to build the library with the repository's flake. Use
`nix develop` for the development shell, which also supplies CERN ROOT
for fixture generation and readback.

## Common workflows

1. [Read a file](reading.md) to inspect keys, select TTree or RNTuple
   fields, and process batches.
2. [Write a file](writing.md) to declare a schema, append values, and
   finalize a new ROOT file.
3. [Check compatibility](../reference/README.md#compatibility-and-evidence)
   for supported class versions, physical layouts, and codec boundaries.

Use the [specialist reference](../reference/README.md) for typed
application views, custom class serialization, RNTuple attributes, and
memory, cancellation, or durability requirements.
