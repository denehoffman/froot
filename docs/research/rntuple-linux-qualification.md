# RNTuple Rust and Linux qualification

Issue [#94](https://github.com/denehoffman/froot/issues/94) extends the
[TTree qualification](ttree-linux-qualification.md) to the combined TTree
and RNTuple runtime on `x86_64-unknown-linux-gnu`. The implementation
baseline is `18763ec910f95712375161cb935391335bcce358` (#93). This slice
extends the verifier and external tests. Both checked-in dependency graphs
use the baseline locks.

| Locked input | SHA-256 |
| --- | --- |
| Repository `Cargo.lock` | `e1caab1b1f2c1cef3b928a77e7d6c6d1e8ad57eaea7e15ac4af47531c259c3ac` |
| External consumer `Cargo.lock` | `c91c4a06a5431a66cea595b2fbbe3ccae9d70b7291853d9875fdb7fe7a0ca11c` |
| Development and ROOT `flake.lock` | `7d8bdb9fd6861b0773111feecd2b3e313b4092060b8f6a4cedf70090a6062014` |
| `tests/fixtures/codec_profiles/matrix.py` | `8ca6f4828e1439ff95deff9e5619a3688815f007c5ec730ff14caeab2a693450` |

The runs used NixOS 26.5 on Linux 6.18.66, ext4, GCC 15.3.0, GNU Binutils
2.46, and Python 3.13.18. Cargo debug info was disabled for the dev and test
profiles. The verifier clears `ZSTD_SYS_USE_PKG_CONFIG` for compilation and
runtime. The runtime reports record the compiler, linker, archiver, and native
build environment.

## Locked compiler discovery

The compile predicate checks repository and external consumer targets for all
16 explicit codec subsets, with separate consumer defaults and default-edge
unification checks. It uses `--locked --offline --all-targets` and the explicit
Linux GNU target. It compiles test and example bodies. The runtime matrix
executes the tests and doctests.

Use cargo-msrv 0.19.3 with the official Rust changelog release index. Run
discovery from a disposable checkout of the qualification changes with the
manifest's `rust-version` line removed. The search covers every patch from
1.85.0, which introduced edition 2024, through the previously verified 1.88.0.

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cargo msrv find --target x86_64-unknown-linux-gnu \
  --min 1.85.0 --max 1.88.0 --include-all-patch-releases --bisect \
  --output-format json --no-log -- \
  python3 -B tests/fixtures/codec_profiles/matrix.py --compile-only \
    --target-dir target/msrv-find 2> msrv-find.jsonl
```

Run verification in the checkout with `rust-version = "1.88"` present.

```sh
cargo msrv verify --target x86_64-unknown-linux-gnu --output-format json --no-log -- \
  python3 -B tests/fixtures/codec_profiles/matrix.py --compile-only \
    --target-dir target/msrv-verify 2> msrv-verify.jsonl
```

`cargo msrv find` reported `version: 1.88.0` and `success: true`.
`cargo msrv verify` reported `is_compatible: true` for the declared minimum.
The bisect tested 1.86.0 and 1.87.0 below the candidate. Direct invocations
of the same predicate checked 1.85.0 and 1.85.1. All four stopped at the
codec-free library build with `E0658` for let chains, including the
`if … && let` expression in `src/rntuple/parallel.rs`. Let chains
stabilized in Rust 1.88.0 for edition 2024. [Rust 1.88.0 release notes](https://blog.rust-lang.org/2025/06/26/Rust-1.88.0/)

The initial sandboxed verification hit `EPERM` inside Rustup's
`wait-timeout` signal handler before the predicate ran. Discovery and
verification then completed outside the sandbox with the same predicate
and locked inputs. Set up the numbered Rustup toolchains before replaying
the commands. In this run cargo-msrv wrote its JSON diagnostics to standard
error.

## Locked Linux runtime

Rust 1.100.1 was current stable on December 9, 2026. [Rust release history](https://blog.rust-lang.org/releases/)

| Toolchain | rustc commit | Cargo commit |
| --- | --- | --- |
| 1.88.0 | `6b00bc3880198600130e1cf62b8f8a93494488cc` | `873a0649350c486caf67be772828a4f36bb4734c` |
| 1.100.1 | `20ddd01716a87c0fcf06ae4752d85a4abc15bcdf` | `3acc79c0c841844675bc53a605922dbfc441e750` |

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
for toolchain in 1.88.0 1.100.1; do
  rustup run "$toolchain" python3 -B tests/fixtures/codec_profiles/matrix.py \
    --target-dir "target/msrv-$toolchain" --report "/tmp/froot-$toolchain-codecs.json"
done
```

| Toolchain | Repository feature sets passed | Repository tests passed across those sets | Consumer profiles passed | Consumer tests passed across those profiles |
| --- | ---: | ---: | ---: | ---: |
| 1.88.0 | 16 | 6,336 | 18 | 199 |
| 1.100.1 | 16 | 6,336 | 18 | 199 |

On both toolchains, the codec-free suite passed 385 tests and the all-codec
suite passed 407. Each repository profile reported three ignored doctests.
The consumer profiles include the explicit subsets, consumer defaults, and
dependency unification through a second default-feature edge.

Each explicit combination runs the complete repository suite and four writer
examples. The suite exercises native, streamed, and attribute values, all four
read codecs and their disabled errors, and actual Linux positional reads,
publication races, sync failures, cancellation, automatic capacity selection,
retained batches, and budget-pressure retry. The external consumer uses its own
byte source and manual mapping with a native RNTuple and a linked set. It
transcodes a pinned ROOT-streamed RNTuple through its registered version 1
decoder and version 2 encoder, then checks every row through its version 2
decoder.

The reports record the selected feature graphs, dependency licenses and
checksums, and linkage evidence. With the corresponding features enabled,
consumer executables contain the bundled version symbols for Zstandard 1.5.7
and XZ 5.8.4. The verifier requires static link directives and checks that
the executables have no dynamic dependency on either library. The existing
codec profiles document the compiler requirements. [Bundled backend details](../../tests/fixtures/codec_profiles/README.md)

## Independent ROOT readback

All seven checks passed in the development shell with ROOT 6.40.04. They cover classic and
modern codec storage, synchronized and cancelled-after-publication files, the
seeded RNTuple corpus, both directions of custom class-version conversion,
mixed TTree and RNTuple files, and native linked sets.

```sh
direnv exec . python3 -B tests/fixtures/path_writer/verify.py --verify
direnv exec . python3 -B tests/fixtures/codec_profiles/verify.py --verify
direnv exec . python3 -B tests/fixtures/rntuple_codecs/verify.py verify
direnv exec . python3 -B tests/fixtures/rntuple_generated/verify.py --verify
direnv exec . python3 -B tests/fixtures/rntuple_custom_streamers/verify.py --verify
direnv exec . python3 -B tests/fixtures/rntuple_attribute_write/verify.py --verify
direnv exec . python3 -B tests/fixtures/mixed_rntuple_writer/verify.py verify
```

## Fresh external resolution

Each numbered toolchain resolved a fresh consumer lock from the live registry
on December 9, 2026. Both locks had SHA-256
`f9f666f94122684a0169945622fd7ef7417bc4f21911b3c70ae0d81b1d28d6ac`.
Each toolchain passed 11 external tests with defaults and 11 without codecs
from its resulting lock. The fresh resolution and locked matrix exercise
separate graphs. [Fresh resolution commands and dependency differences](ttree-linux-qualification.md#fresh-external-resolution)
