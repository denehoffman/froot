# Developer notes

## Build and test

Rust 1.88 is the minimum supported compiler. The qualified target is
`x86_64-unknown-linux-gnu`. The Nix flake pins the Rust tools, a C and C++
toolchain, and CERN ROOT 6.40.04. Use `nix develop` to enter the shell,
`nix build` to build the library, and `nix fmt` to format the flake.
With a configured direnv shell hook, a local `.envrc` containing
`use flake .` provides the same development shell.
[Rust and Linux qualification](research/rntuple-linux-qualification.md)

Routine Rust checks run without CERN ROOT.

```sh
cargo check --locked
cargo test --locked
cargo test --locked --doc
cargo doc --no-deps --open
```

`cargo test --doc` includes examples from the README, user guide, and
specialist reference. Examples marked `ignore` illustrate partial
workflows that depend on surrounding setup.

## Edit the manual

Edit the Markdown under `docs/book/guide/` and `docs/book/reference/`. The
chapter order lives in `docs/book/SUMMARY.md`. The same files render on GitHub
and feed the crate's doctests. The book links to supporting repository
files at the checked-out commit.

```sh
nix develop -c mdbook build
nix develop -c mdbook serve --open
```

The generated book is under `target/book/`. Use `cargo doc --no-deps` to
build the separate API reference under `target/doc/`.

## Independent ROOT checks

From the checkout, enter the pinned shell and run the corpus verifier.
It checks stored fixture manifests and reopens fresh writer outputs
where applicable.

```sh
nix develop
root-config --version
python3 -B tests/fixtures/qualify.py --output /tmp/froot-root-corpus.json
```

The path writer check includes schema-based TTree and RNTuple skims,
mixed object branches, UserInfo aliases, directories, named objects and
historical trees and histograms. To rerun just these checks use
`python3 -B tests/fixtures/path_writer/verify.py --skims` in the pinned shell.

Each fixture directory documents how to regenerate or verify its own
inputs and outputs. Where provided, `--check` replays the stored hashes
without ROOT. The feature matrix and pinned toolchain commands are in the
[release qualification report](research/release-qualification.md).

## Fixture and format evidence

| Area | Evidence |
| --- | --- |
| Container, directories, and publication | [Keys and directories](../tests/fixtures/root_keys/README.md), [multi-dataset writer](../tests/fixtures/multi_file_writer/README.md), and [path publication](../tests/fixtures/path_writer/README.md). |
| TTree data | [Scalars](../tests/fixtures/ttree_scalars/README.md), [fixed arrays](../tests/fixtures/ttree_fixed/README.md), [counted arrays](../tests/fixtures/ttree_counted/README.md), [vectors](../tests/fixtures/ttree_vectors/README.md), [strings](../tests/fixtures/ttree_strings/README.md), and [projections](../tests/fixtures/ttree_projection/README.md). |
| TTree writer and compression | [Scalar writer readback](../tests/fixtures/ttree_write/README.md), [zlib](../tests/fixtures/ttree_zlib/README.md), [LZ4](../tests/fixtures/ttree_lz4/README.md), [Zstandard](../tests/fixtures/ttree_zstd/README.md), and [XZ](../tests/fixtures/ttree_xz/README.md). |
| RNTuple data and failure cases | [Discovery](../tests/fixtures/rntuple_discovery/README.md), [seeded inputs and mutations](../tests/fixtures/rntuple_generated/README.md), and [mixed-file readback](../tests/fixtures/mixed_rntuple_writer/README.md). |

The [specialist reference](book/reference/README.md) links to more fixtures
for specific class layouts and RNTuple field types. Container framing can
be cross-checked with the pinned [TFile implementation](https://root.cern.ch/doc/v640/TFile_8cxx_source.html)
and [directory key-list reader](https://root.cern.ch/doc/v640/TDirectoryFile_8cxx_source.html).
See the [glossary](../GLOSSARY.md) and [architecture decision](adr/0001-shared-model-and-extension-seams.md)
for project terminology and public interface boundaries.

## Benchmarks

- [Primitive TTree benchmark](../benchmarks/ttree_primitives/README.md)
- [Extended TTree matrix](../benchmarks/ttree_matrix/README.md)
- [RNTuple benchmark matrix](../benchmarks/rntuple_matrix/README.md)
- [Controlled calibration evidence](../benchmarks/rntuple_matrix/controlled/README.md)
