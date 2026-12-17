# TTree Rust and Linux qualification

The verified minimum is **Rust 1.88.0**, recorded as `rust-version = "1.88"`.
The qualification for [#64](https://github.com/denehoffman/froot/issues/64)
uses `x86_64-unknown-linux-gnu`. The implementation baseline is
`84e26f122b4a89370652245ce752c86cc4c10977` (#63). This slice adds the
compile-only verifier, the manifest declaration, and an explicit lifetime
for a borrowed test input. The library implementation and both dependency
locks are the baseline's.

## Locked compiler discovery

The search used cargo-msrv 0.19.3 and the official Rust changelog release
index. It included every patch from 1.85.0 through 1.88.0. Edition 2024
provides the lower bound. The upper bound came from a preliminary 1.88.0
build that reached the integration tests, where one test needed a separate
binding for its borrowed array. This keeps the boundary test independent of
any newer stable toolchain selected separately for runtime qualification.

Run discovery in a disposable checkout of this slice with the `rust-version`
line removed from `Cargo.toml`.
The same custom predicate owns `--locked`, `--offline`, `--all-targets`, the
explicit target, and each independent Cargo feature selection. It checks the
repository and external consumer for all 16 codec subsets, plus the consumer
default and unified dependency cases. Test and example bodies are compiled
during discovery. Execution and doctests are covered by the runtime gate.

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cargo msrv find --target x86_64-unknown-linux-gnu \
  --min 1.85.0 --max 1.88.0 --include-all-patch-releases --bisect \
  --output-format json --no-log -- \
  python3 -B tests/fixtures/codec_profiles/matrix.py --compile-only --target-dir target/msrv-find
```

Restore `rust-version = "1.88"` before verification. The matrix selects Cargo,
rustc, and rustdoc from the requested Rustup toolchain even when a standalone
compiler precedes Rustup on `PATH`.

```sh
cargo msrv verify --target x86_64-unknown-linux-gnu --output-format json --no-log -- \
  python3 -B tests/fixtures/codec_profiles/matrix.py --compile-only --target-dir target/msrv-find
```

`cargo msrv find` reported `version: 1.88.0` and `success: true`. With the
manifest declaration present, `cargo msrv verify` reported `is_compatible: true`
for 1.88.0. The bisect exercised 1.86.0 and 1.87.0 below the candidate. Direct
runs of the same predicate exercised 1.85.0 and 1.85.1. All four stopped in
the codec-free library build with `E0658` on let chains. One source location
is the `Pointer::Reference` let chain in `src/ttree.rs`. Rust 1.88.0 stabilized
let chains for edition 2024. [Rust 1.88.0 release notes](https://blog.rust-lang.org/2025/06/26/Rust-1.88.0/)

| Locked input | SHA-256 |
| --- | --- |
| Repository `Cargo.lock` | `e1caab1b1f2c1cef3b928a77e7d6c6d1e8ad57eaea7e15ac4af47531c259c3ac` |
| External consumer `Cargo.lock` | `c91c4a06a5431a66cea595b2fbbe3ccae9d70b7291853d9875fdb7fe7a0ca11c` |

The external runtime graph spans `miniz_oxide 0.9.1`, `adler2 2.0.1`,
`simd-adler32 0.3.10`, `lz4_flex 0.14.0`, `zstd-sys 2.1.1+zstd.1.5.7`,
`liblzma-sys 0.4.9`, and `xxhash-rust 0.8.19`. The locks also freeze the
build dependencies, including `cc 1.12.0` and `find-msvc-tools 0.1.16`.
The matrix's JSON report records the exact resolved target graph per feature
set, checksums, and native linkage. The codec-free external graph retains
`xxhash-rust` with mandatory `xxh3`. The repository's test graph also includes
the `flate2 1.1.10` dev dependency.

The run used numbered Rustup toolchains in a temporary toolchain home,
NixOS 26.5 on Linux 6.18.66 with an ext4 workspace, Python 3.13.18, GCC 15.3.0,
and GNU Binutils 2.46. The shell used default Rust compiler/linker flags and
the two Cargo profile variables above. The matrix clears the Zstandard
pkg-config override and checks the bundled linkage. A preliminary Rust 1.91.1
probe using an older local Nix Rustup installation failed to link because
its linker wrapper referred to a removed Nix store path. That diagnostic
describes the installation and was outside the bounded search. Setup, download,
and linker failures during discovery require a working environment and a rerun
before they can establish a compiler boundary.

## Runtime and independent readback

Run the locked runtime matrix and complete repository default-feature suite
on the minimum and the numbered current stable release. Run the direct Cargo
commands outside `direnv` with Rustup's shims ahead of standalone Rust tools.
Rust 1.100.1 was current stable on December 8, 2026. [Rust release history](https://blog.rust-lang.org/releases/)

| Toolchain | rustc commit | Cargo commit |
| --- | --- | --- |
| 1.88.0 | `6b00bc3880198600130e1cf62b8f8a93494488cc` | `873a0649350c486caf67be772828a4f36bb4734c` |
| 1.100.1 | `20ddd01716a87c0fcf06ae4752d85a4abc15bcdf` | `3acc79c0c841844675bc53a605922dbfc441e750` |

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
for toolchain in 1.88.0 1.100.1; do
  rustup run "$toolchain" python3 -B tests/fixtures/codec_profiles/matrix.py \
    --target-dir "target/msrv-$toolchain" --report "/tmp/froot-$toolchain-codecs.json"
  rustup run "$toolchain" cargo test --locked --offline --all-features \
    --target x86_64-unknown-linux-gnu --target-dir "target/msrv-$toolchain-full"
done
```

These gates exercise actual local file I/O, path publication, and capacity
selection. The tests cover positioned reads, no-clobber races, full-file
replacement, file and directory synchronization failures, cancellation both
before and after publication, and explicit and automatic budgets. The codec
matrix additionally executes external consumers, doctests, and writer examples.
All 16 codec subsets passed on each toolchain, as did the consumer default and
unification cases. The complete repository suite passed 375 tests on each.
The four Nix output definitions configure build environments. Runtime evidence
here is for the Linux GNU target above.

Pinned ROOT is a separate oracle. The development shell uses Rust 1.98.1 and
ROOT 6.40.04. Its path publication oracle reopened synchronized and
cancelled-after-publication outputs and checked the resulting files against
the recorded layout and hash. The mixed codec producer and readback fixture
from #63 also remains independently reproducible there.

```sh
direnv exec . python3 tests/fixtures/path_writer/verify.py --verify
direnv exec . python3 tests/fixtures/codec_profiles/verify.py --verify
```

## Fresh external resolution

On December 8, 2026, both Cargo versions independently resolved the same
fresh external lockfile with SHA-256
`f9f666f94122684a0169945622fd7ef7417bc4f21911b3c70ae0d81b1d28d6ac`.
Both consumers passed nine tests each with defaults and nine with no codecs.

| Package | Checked-in consumer lock | Fresh consumer lock |
| --- | --- | --- |
| `cc` | `1.12.0` | `1.13.0` |
| `find-msvc-tools` | `0.1.16` | `0.1.17` |
| `getrandom` | `0.4.3` | `0.4.4` |
| `r-efi` | `6.0.0` | `7.2.0` |

To repeat the external resolution check, start each toolchain with a separate
copy of the consumer manifest and an empty lockfile location. Use the live
registry to resolve, then execute the default and minimal consumer tests from
each resulting lock. Use the same Rustup-first shell as the runtime commands.
This samples downstream resolution at the time of the run.

```sh
repo=$PWD
fixture="$repo/tests/fixtures/custom_streamers/consumer"
fresh=$(mktemp -d)
for toolchain in 1.88.0 1.100.1; do
  work="$fresh/$toolchain"
  mkdir "$work"
  sed -e "s|path = \"../../../..\"|path = \"$repo\"|" \
      -e "s|path = \"default-edge\"|path = \"$fixture/default-edge\"|" \
      "$fixture/Cargo.toml" > "$work/Cargo.toml"
  ln -s "$fixture/src" "$fixture/tests" "$work"
  rustup run "$toolchain" cargo generate-lockfile --manifest-path "$work/Cargo.toml"
  rustup run "$toolchain" cargo metadata --locked --manifest-path "$work/Cargo.toml" \
    --format-version 1 --filter-platform x86_64-unknown-linux-gnu > "$work/graph.json"
  rustup run "$toolchain" cargo test --locked --offline --manifest-path "$work/Cargo.toml" \
    --target x86_64-unknown-linux-gnu --test codec_profiles --test public_seams
  rustup run "$toolchain" cargo test --locked --offline --manifest-path "$work/Cargo.toml" \
    --target x86_64-unknown-linux-gnu --test codec_profiles --test public_seams --no-default-features
done
```
