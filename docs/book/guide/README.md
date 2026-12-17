# User guide

Start with the [TTree skim](../../../README.md#quick-example) to see a
complete read, cut and write loop. The examples below run on small files
included with froot.

## Try the examples

From the source checkout, run `cargo run --example read` to inspect the
weights and polarization histogram in a small ROOT 6.24.04 file. The default
features include the required zlib decoder. Run
`cargo run --example skim -- selected.root` with an unused output path to
keep selected events from a tree with several branch types and reopen the result.

Rustdoc groups the types by task. Look under `froot::tree` for branches,
`froot::rntuple` for fields, `froot::objects` for named objects and
`froot::writing` for file output. Direct imports such as `froot::TH1D`
and `froot::TTree` also work.

## Installation

Build with Rust 1.88 or later. For the 0.1 release, add this dependency
to `Cargo.toml`.

```toml
[dependencies]
froot = "0.1"
```

To try the code before publication or test a local change, use a path
dependency. Adjust the path to point to your checkout.

```toml
[dependencies]
froot = { path = "../froot" }
```

If you have repository access, you can also use a Git dependency.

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
| `lz4` | Yes | Yes, fast LZ4 |
| `zstd` | Yes | Yes |
| `lzma` (ROOT's XZ blocks) | Yes | Yes |

Cargo enables all four codecs and the `libdeflate` zlib accelerator
by default. Building libdeflate, Zstandard or XZ requires a native C toolchain.
For pure Rust zlib support, use `default-features = false, features = ["zlib"]`.
You can add `lz4` to that list. For accelerated zlib alone, use
`default-features = false, features = ["libdeflate"]`. The `libdeflate` feature
enables `zlib` automatically.

Reading a payload or opening a writer that requires a disabled codec returns
`ErrorKind::Unsupported`. See [output compression](writing.md#select-output-compression)
and [codec build profiles](../../../tests/fixtures/codec_profiles/README.md).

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
4. [Work with histograms, profiles and graphs](histograms.md) to read bin
   contents, fill a profile or save a graph with error bars.
5. [Check compatibility](../reference/README.md#compatibility-and-evidence)
   for supported class versions, physical layouts, and codec boundaries.

Use the [specialist reference](../reference/README.md) for typed
application views, custom class serialization, RNTuple attributes, and
memory, cancellation, or durability requirements.
