# User guide

Use `froot::open` to read a local ROOT file and `froot::create` to write
a new one. The quick example shows how to skim a TTree to disk using its
original schema. [Quick example](../../../README.md#quick-example)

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
qualified platform. [Codec build profiles](../../../tests/fixtures/codec_profiles/README.md)

### Nix

Run `nix build` to build the library with the repository's flake. Use
`nix develop` for the development shell, which also supplies CERN ROOT
for fixture generation and readback.

## Common workflows

1. [Open a file](reading.md) to inspect keys, navigate directories, and
   read a named object.
2. [Iterate over a TTree or RNTuple](iteration.md) to read rows, a single
   branch or field, or batches of selected data.
3. [Write a file](writing.md) to skim a dataset, write named objects, and
   publish a finished ROOT file.
4. [Check compatibility](../reference/README.md#compatibility-and-evidence)
   for supported class versions, physical layouts, and codec boundaries.

Use the [specialist reference](../reference/README.md) for typed
application views, custom class serialization, RNTuple attributes, and
memory, cancellation, or durability requirements.
