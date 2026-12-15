# TTree and RNTuple release qualification

Both release milestones require correctness evidence and an approved
performance reference. [TTree qualification](https://github.com/denehoffman/froot/issues/69)
[RNTuple qualification](https://github.com/denehoffman/froot/issues/97)
[Release gates](../design/acceptance-gates.md#release-contract)

## Performance status

Both milestones remain open. The exclusive CMU run matched 55 of 69 TTree
configurations against their proposed limits, and 16 of 18 RNTuple
configurations were stable across both runs and met their candidates.
The remaining write timings were variable on the node's rotating system
disk. Completing the performance gate requires a stable reference with
the declared file-sync boundary. The earlier ROOT corpus and Rust feature
matrix still apply because the runtime source and locks are unchanged.
[Controlled calibration and replay](../../benchmarks/rntuple_matrix/controlled/README.md)

## Verified compatibility scope

The producer and independent readback use ROOT 6.40.04. Routine Rust tests
exercise the original ROOT bytes with ROOT absent at runtime. Per-fixture
manifests record producer flags, observed stored types and layouts, hashes,
and writer oracles. They are the exact inventory for individual combinations.
The replay passed all 31 TTree and 20 RNTuple verifier commands against
runtime revision `64e1d4fd44550319c191703ebe9ddf07a8b285b1`.
The report records the command outcomes and manifest hashes.
[ROOT corpus report](release-evidence/root-corpus.json.xz)

| Format | Read evidence | Write and readback evidence |
| --- | --- | --- |
| TTree | Boolean and full-width numeric leaves, fixed/count arrays and multi-leaf records, primitive and physics vectors, std::string/TString/C-string encodings, on-file StreamerInfo records, custom class versions 1 and 2, TLorentzVector 4, TVector3 3, and TClonesArray 4. Dense clones cover objectwise, memberwise and split layouts, with sparse holes and trailing extent verified in objectwise storage. The catalog exercises literal names, cycles, directories, named objects, and scoped UserInfo. | Fixed declared schemas and class targets, bounded append, objectwise clones, supported UserInfo and named-object metadata, zlib or raw, and finalized multi-key files. The generated corpus includes ordinary and large-position layouts. |
| Embedded RNTuple | Epoch-1 anchors, native scalar/record/collection/fixed-array/string/optional/variant fields, split and unsplit columns, alternate representations, stored projections, deferred slots, and compatible shared page locators. Streamed evidence covers TLorentzVector 4, TVector3 3, admitted objectwise clones, and custom class versions 1 and 2. Linked native attribute sets use schema 1.0 with half-open owner ranges. | Fixed native and admitted streamed schemas, linked native attributes, raw and zlib pages, and finalization in files containing TTree and RNTuple keys. ROOT checks owner/attribute links and range bounds, schema and class versions, physical page and cluster inventories, and the values. |
| Shared container | Positioned file and caller-defined sources, finalized embedded files and bounded owner accounting. Codec builds separately exercise raw, zlib, LZ4, Zstandard and XZ reads when enabled. | Finalized seekable destinations and local Linux path publication with no-clobber and explicit replacement policies. Failure tests cover sync, cancellation, races, bounded retained storage, and preservation of completed output. |

The scalar TTree fixtures record TTree 20, TBranch 13, TLeaf 2, TLeafI 1,
TBasket 3, and TKey 1004. The catalog also includes TKey 4. The pinned
RNTuple discovery fixtures record anchor class version 2 and binary format
version 1.0.2.0. The individual manifests specify the other admitted class
and on-file encodings. [Scalar TTree fixture](../../tests/fixtures/ttree_i32/README.md)
[RNTuple discovery fixture](../../tests/fixtures/rntuple_discovery/README.md)

The verified platform is `x86_64-unknown-linux-gnu`. Older ROOT releases,
arbitrary C++ streamer execution, unsupported historical physics layouts,
sparse memberwise/split clones, existing-file modification, remote access,
and LZ4/Zstandard/XZ writers are outside this original corpus.
[Subsequent writer checks](../../tests/fixtures/codec_profiles/README.md#writer-readback)
cover all four compression algorithms. The RNTuple exclusions
also cover bare/epoch-0 containers, unrecognized critical and nested-deferred
features, reduced-precision fields, writer-side schema additions and aliases,
and nested or streamed attribute payloads. See the detailed
[TTree scope](../design/milestone-one-compatibility.md) and
[RNTuple scope](../design/rntuple-milestone.md).

## Compiler and dependency scope

The runtime checks use Rust 1.88.0 and 1.100.1, the minimum and the current
stable release on December 9, 2026. The runtime source and dependency locks
match the earlier qualification. Its compiler search, bundled codec linkage,
and fresh external consumer checks apply to this source. [Compiler qualification](rntuple-linux-qualification.md)
[Rust release history](https://blog.rust-lang.org/releases/)

| Toolchain | Repository codec combinations passed | External consumer configurations passed |
| --- | ---: | ---: |
| [Rust 1.88.0](release-evidence/rust-1.88.0.json.xz) | 16/16 | 18/18 |
| [Rust 1.100.1](release-evidence/rust-1.100.1.json.xz) | 16/16 | 18/18 |

Each archived report records the locked dependency graphs, bundled native
linkage, and exact compiler and target. Use `xz -dc` to read the JSON reports.

## Reproduce the correctness checks

The pinned oracle command reopens valid fixtures and fresh writer output
through the individual fixture verifiers. It uses verification modes that
preserve the recorded corpus. Routine Rust tests cover traceable malformed
mutations as well as resource limits, source short reads, append and finish
failure, and publication ordering.

```sh
direnv exec . python3 -B tests/fixtures/qualify.py --output /tmp/froot-root-corpus.json
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
for toolchain in 1.88.0 1.100.1; do
  rustup run "$toolchain" python3 -B tests/fixtures/codec_profiles/matrix.py \
    --target-dir "target/msrv-$toolchain" --report "/tmp/froot-release-$toolchain.json"
done
```
