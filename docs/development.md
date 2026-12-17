# Developer notes

## Where to make a change

Start with the [runnable skim](../examples/skim.rs). It follows one entry
from `open` to `finish`. The [crate root](../src/lib.rs) groups the public
names and keeps direct imports available. The [architecture decision](adr/0001-shared-model-and-extension-seams.md)
explains which interfaces callers can extend.

1. [Storage](../src/io.rs) supplies positional reads. The [container](../src/container.rs)
   resolves directories, keys and cycles. A named object goes through
   [objects](../src/objects.rs), which owns its payload independently of the key.
2. [TTree](../src/ttree.rs) and [RNTuple](../src/rntuple.rs) discover
   their own layouts. A projection binds requested fields and any required
   counters. The [schema](../src/schema.rs) preserves names, shapes and
   the information a skim needs to reconstruct branches.
3. A prepared reader loads baskets or pages into [event batches](../src/batch.rs).
   [Rows](../src/everyday.rs) keep a batch alive. Add a scalar accessor
   once in [batch/scalar](../src/batch/scalar.rs) for both rows and columns.
   Use [mapping](../src/mapping.rs) for application-specific Rust views.
4. [PathWriter](../src/writer/path.rs) manages staging and publication.
   [MultiFileWriter](../src/writer/multi.rs) coordinates keys and shared
   declarations. The [classic writer plan](../src/writer/plan.rs) selects
   an output mode once. [Mixed trees](../src/writer/counted/skim.rs) prepare
   each branch and validate a row or column batch before accepting it.
   [RNTuple output](../src/writer/rntuple.rs) owns its separate page layout.

## Maintaining the optimized paths

- [TTree basket traversal](../src/ttree/baskets.rs) finds the intersecting
  baskets, checks entry coverage and manages reuse. A branch decoder only
  interprets its entry bytes. [RNTuple caching](../src/rntuple/cache.rs)
  follows cluster and page boundaries instead.
- [SkimFields](../src/writer/input.rs) matches top-level names for both
  writers. A matching order lets the writer use positions. Reordered rows
  still need name lookup. Test both with same-typed fields so a swap is
  visible in [readback](../tests/path_writer.rs).
- [zlib](../src/compression/zlib.rs) chooses a backend and accounts for
  workspace. Keep ROOT framing and the decision to store raw bytes outside
  the backend. Test with and without the `libdeflate` feature.

## Add a version of a physics class

Start with a file written by ROOT. Check the class version in the stored
frame, the StreamerInfo checksum and the ordered members. The ROOT release
number and the key cycle are separate from the class version. For example,
[`src/physics.rs`](../src/physics.rs) describes the current four-vector as

```rust
pub(crate) const LORENTZ_V4: ClassVersion = ClassVersion {
    name: b"TLorentzVector",
    version: 4,
    checksum: 0xe3dec1a1,
    layout: Layout::Lorentz,
};
```

1. Keep the old descriptor. For a new version, add a descriptor with its
   own version and verified checksum. Reuse `Layout::Lorentz` only if the
   base, `fP`, `fE` and their encoding still match. Give a changed layout
   its own validation and child bindings. An ordinary counted object can
   reuse the [field plan](../src/objects/conventional.rs).
2. Add the descriptor to `OBJECTWISE` for reading. The registry selects
   the exact class and version before checking the dictionary. Test both
   versions and a file with the wrong checksum or child version. A
   handwritten streamer may require its own factory even if the checksum
   stays the same. See the [two-version example](../tests/fixtures/custom_streamers/README.md).
3. To enable writing, export the matching [ROOT dictionary](../tests/fixtures/physics_write/README.md)
   with `metadata.py`, retain the existing declarations and check
   `embedded_versions`. Add the descriptor to `WRITABLE`. Callers select
   a version with `EncodeTarget::objectwise(b"TLorentzVector", 4)`.
   Reopen the output in ROOT. Change `BRANCH_DEFAULTS` only when a
   class-name-only `TBranchObject` should start writing the new version.
4. Test memberwise collections, split branches, `vector<TLorentzVector>`
   and RNTuple fields separately before adding the version to those
   readers. Each stores different evidence about the class layout.

## Changes and regression tests

| Change | Implementation and evidence |
| --- | --- |
| New object class | Start with [decoders](../src/decoder.rs) and [encoders](../src/encoder.rs). Use [conventional records](../tests/conventional_records.rs) for ordinary layouts. A registered unsplit object should work through [branch preparation](../src/encoder/branch.rs) without adding a schema variant. |
| Typed named object | Expose the ROOT spelling under [objects](../src/objects.rs). Reuse the [metadata codecs](../src/objects/metadata.rs) for standard records. Dense histograms share [binning](../src/objects/histogram.rs) and [ROOT framing](../src/objects/histogram/payload.rs). [Profiles](../src/objects/histogram/profile.rs) and [graphs](../src/objects/graph.rs) reuse the [plot fields](../src/objects/plots.rs). Verify [histograms](../tests/fixtures/histogram/README.md) and [profiles and graphs](../tests/fixtures/plots/README.md) in C++ ROOT. |
| Compression | The [block encoders](../src/compression/encode.rs) share framing, resource checks and [parallel execution](../src/compression/encode/parallel.rs). [Writer staging](../src/writer/compressed.rs) handles fallback for keys, baskets and pages. Check all feature combinations and [reopen froot output with ROOT](../tests/fixtures/codec_profiles/README.md#writer-readback). |
| Historical class version | Match the stored class version and dictionary in [TTree layouts](../src/ttree/layout.rs) or [histogram layouts](../src/objects/histogram/layouts.rs). Add a producer fixture and a mismatched-layout test. |
| UserInfo collection | Preserve link positions and options in the [collection reader](../src/ttree/user_info/collections.rs) and [copy writer](../src/writer/user_info/collections.rs). Keep convenience views in [strings](../src/ttree/user_info/strings.rs). Verify shared and equal-but-distinct targets. |
| New output layout | Check the plan, size estimate, empty output and failed append. Add an independent ROOT readback to the [fixture verifier](../tests/fixtures/qualify.py). |

Retain the file's [memory budget](../src/resources.rs) when constructing
owned buffers and batches. Tests should exercise public interfaces and
confirm that a failed operation leaves prior accepted data usable.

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

## Check the release archive

From a clean checkout, build the package and run its tests from the
extracted source. The extra test run catches missing inputs that are
available only in a checkout. For 0.1.0 with Cargo's default target
directory, run the following commands.

```sh
cargo package --locked --list
cargo package --locked
cargo test --locked --manifest-path target/package/froot-0.1.0/Cargo.toml
```

The manifest includes the guide chapters used by doctests, the example and
benchmark sources, the test fixtures and their provenance notes. Use a
full checkout for fixture generators, design documents, research reports
and benchmark measurements. Keep shared Rust fixtures outside nested
Cargo packages. Cargo leaves those packages out of the archive.

The [release contract](design/acceptance-gates.md#release-contract) defers
controlled performance calibration for 0.1.0. The correctness, independent
readback and resource checks still apply.

## Platform checks

[Portable tests](../.github/workflows/portable-tests.yml) run on native
x86-64 and Arm64 hosts for Linux, macOS and Windows. Each job selects the
matching stable Rust toolchain and prints its host triple. Windows jobs
use MSVC. The default build includes the bundled Zstandard and XZ libraries.
The other runs cover raw storage and the pure Rust compression backends.

```sh
cargo test --locked
cargo test --locked --no-default-features
cargo test --locked --no-default-features --features zlib,lz4 --test write_compression
```

The [codec matrix](../tests/fixtures/codec_profiles/README.md) exercises
all 24 feature combinations and the separate consumer crate on
Linux x86-64. Cross-compilation checks the bindings and linker. Native runs
exercise filesystem behavior, memory detection and codec execution.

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
historical trees and [histograms](../tests/fixtures/histogram/README.md#historical-releases).
To rerun just these checks use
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

- [Local TTree and RNTuple scan and skim benchmarks](../benchmarks/scan/README.md)
- [Local TTree and RNTuple write benchmark](../benchmarks/write/README.md)
- [Primitive TTree benchmark](../benchmarks/ttree_primitives/README.md)
- [Extended TTree matrix](../benchmarks/ttree_matrix/README.md)
- [RNTuple benchmark matrix](../benchmarks/rntuple_matrix/README.md)
- [Controlled calibration evidence](../benchmarks/rntuple_matrix/controlled/README.md)
