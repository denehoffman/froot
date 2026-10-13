# Initial crate build and support profile

Decision ticket: [Define initial crate features, dependencies, toolchain, and platform support](https://github.com/denehoffman/froot/issues/18).

The user approved the documents and their commit/push on 2026-10-12.
Canonical decision: [release-policy resolution](https://github.com/denehoffman/froot/issues/18#issuecomment-6138099428).
No runtime Cargo features or dependencies,
production implementation, compiler installations, or CI jobs are added here.
The user separately requested adding `cargo-msrv` to the development shell.

## Confirmed policy

- ROOT format interpretation, class/schema handling, and file workflows are
  implemented in Rust. CERN ROOT remains producer/readback tooling and is not
  a runtime dependency. Prefer mature Rust compression/checksum implementations,
  but established C-backed libraries are eligible when they are the better
  developed choice. Avoid choosing a less developed implementation merely to
  eliminate native code. Native backend requirements must be explicit.
- Keep the initial `std`-based reading and writing interfaces together. Features
  isolate meaningful optional dependencies, chiefly compression. The default
  build targets the complete first TTree milestone; deliberately reduced builds
  report unavailable codecs explicitly. Compiled features do not themselves
  establish demonstrated compatibility. `no_std`, async, macros, and external
  data-library integrations are deferred.
- The first release support target is `x86_64-unknown-linux-gnu`, subject to the
  agreed build, runtime, publication, and interoperability gates. Other targets
  remain candidates until validated; Nix output definitions do not prove support.
- Use the user's installed `cargo-msrv` to find and verify the implementation's
  minimum compiler reproducibly, rather than selecting a number manually. Its
  verification profile and dependency resolution must be recorded. The empty
  starter crate cannot establish the future implementation's minimum. The
  pinned development compiler and the verified minimum remain separate.
- Include `cargo-msrv` in the pinned Nix development shell, as requested by the
  user, so direnv supplies the verification tool alongside Rust and ROOT.
  `direnv exec .` was verified to select the Nix package's version 0.19.3.

## Confirmed compression direction

Begin with `flate2` using an explicit Rust backend for zlib, `lz4_flex` for raw
LZ4 blocks, `zstd`/`zstd-safe` backed by libzstd, `xz2` backed by liblzma for
ROOT's XZ/LZMA2 transport, and `xxhash-rust` for required hashes. This is a
provisional shortlist, not final dependency pins or verified compatibility.
A focused framing, integrity, and workspace-accounting probe must qualify the
selection before it is locked.
The follow-on ticket is [Validate compression backends and bounded workspace with a throwaway prototype](https://github.com/denehoffman/froot/issues/19).

Default features include `zlib`, `lz4`, `zstd`, and `lzma`, independently optional.
With defaults disabled, support uncompressed reading and writing. `zlib` adds
reading and writing; the other codec features initially add reading. Required
integrity checks remain mandatory when their codec is enabled. Enabling another
codec does not silently grant its writer capability.

| Build selection | Intended compiled capabilities |
| --- | --- |
| No default features | Shared model, registries/mappings, metadata/owner interfaces, and uncompressed TTree read/write |
| `zlib` | Zlib reading and writing |
| `lz4` | ROOT-framed raw LZ4 block reading and required XXH64 verification |
| `zstd` | ROOT-framed Zstandard reading with required stream integrity |
| `lzma` | ROOT-framed XZ/LZMA2 reading with required stream integrity |
| Default | All four codec features, targeting the full first-milestone profile |

Every subset of the four codec features is valid. Reading and writing are not
separate Cargo features. Disabled compression is reported explicitly when it is
needed for an interpretation, including required container/metadata dependencies;
it is not a malformed-input diagnosis or permission to ignore checksums. Optional
dependencies disappear from a minimal resolved graph where nothing else enables
them. Cargo feature unification must be inspected in the resolved graph rather
than assuming one `default-features = false` edge controls every consumer.

RNTuple remains the subsequent implementation milestone. These feature names do
not promise RNTuple support, Zstandard/LZ4/XZ writing, unsupported class versions,
or every possible transport combination. Capability reporting describes the
actually built and demonstrated source/target interpretation.

## Backend build and dependency qualification

Use bundled native sources for the initial libzstd/liblzma build profile, with
the C compiler requirement documented. Do not let `xz2`'s ordinary system-library
probe silently choose that profile's implementation. Qualify explicit bundled
build settings and record the resolved source/library versions, dependency
features, linking, and relevant environment. A separately supported system-library
profile is deferred. Bundled source selection improves reproducibility but does
not remove compiler, linker, environment, or native-source verification needs.

The probe selects exact crate/backend versions and validates framing, integrity,
creation/reset/drop, retained/transient workspace and allocator integration.
Inspect maintenance/API suitability and the complete license inventory, including
bundled native code. Library window/memory limits and context-size observations
do not themselves admit native allocations before they happen. A backend that
cannot meet the agreed hard accounting contract needs an adapter change or a
different selection; language preference does not relax that requirement.

Core Rust format/schema/batch/streamer work never delegates interpretation to
CERN ROOT. Existing Rust dependencies are eligible where they supply a justified
function; this shortlist is not a requirement to write ordinary utilities from
scratch or an approval for unrelated runtime frameworks.

## Confirmed configuration direction

Provide an automatic finite memory budget rather than requiring every caller
to supply one. In bytes, the automatic default is:

```text
capacity = min(usable physical RAM, detectable applicable container ceilings)
default_budget = min(8_000_000_000, floor(4 * capacity / 5))
```

Eight GB means decimal bytes. Detect capacity once when opening a file reader or
creating a file writer; compute the percentage with overflow-safe integer
arithmetic and checked conversions. Use total usable capacity rather than current
free/available memory. Discoverable finite cgroup limits, including applicable
ancestors, cap host RAM. Missing or unreadable information is not silently
unlimited; if capacity cannot be determined reliably, return a configuration
error explaining that an explicit byte budget is required.

The Linux detector must account for controller/mount mapping, unlimited values,
and expected root versus unexpected non-root missing controls. Detection reports
the basis of the resolved limit. Namespaces can hide constraints and administrator
changes can occur after sampling; this is a default based on discoverable capacity
at construction, not a promise that every future operation avoids OS exhaustion.
An explicit budget bypasses automatic detection and may exceed eight GB or 80%
of RAM. The automatic cap is not a hard ceiling on caller-selected limits.

The default establishes the existing file-wide accounting scope: metadata,
dataset work, loaded objects, caches, retained batches, and known finalization
workspace share it. Retained allocation charges outlive the reader. Separate
file owners retain separate budgets; there is no implicit process-wide division
of RAM. A limit is an accounting/admission ceiling, not an upfront reservation or
allocation of that memory, and does not impose a process-RSS guarantee. Explicit
limits must be finite and valid; work that cannot fit reports resource pressure
or the agreed terminal writer failure rather than silently raising the ceiling.

Batch and basket targets remain distinct, with measured documented defaults.
Single-worker execution and no-clobber publication remain defaults. Stronger
concurrency and durability are explicit requests. Actual source and prepared-plan
capabilities qualify parallel work; disabled or unavailable capabilities fail
explicitly. Runtime worker/cache/in-flight settings remain bounded by admission.
No worker feature or extra scheduling dependency is required solely to make the
initial synchronous path work. No spill-to-disk or automatic limit growth is added.

The eight-GB automatic ceiling is a chosen user policy, not a calibrated optimal
working set. Batch, decoded-byte, and basket targets still need measured defaults
before release. Explicit compression/target options remain separate from compiled
codec availability. Do not invent numerical throughput thresholds or tuning
values here; use the agreed calibration process.

## Compiler discovery and verification matrix

Use the installed `cargo-msrv` to discover and verify one crate minimum against
the implemented supported profiles, then record it as `rust-version`. No minimum
is inferred from the development compiler or this empty starter. Freeze the
revision, dependency lock, cargo-msrv version, search domain, target, Cargo/native
build configuration, environment and exact verifier; retain diagnostics and the
measured result. Record patch-level search scope and investigate the lower boundary
and unusual nonmonotonic failures rather than treating unavailable toolchains or
linker/setup failures as language incompatibility.

A custom verifier carries its own Cargo feature/target flags and uses locked
dependencies. Check all sixteen subsets of the four optional compression features
independently, with applicable ROOT-free build/tests; all-features alone cannot
verify disabled-feature behavior. Include implemented examples, external mapping/
codec consumer checks and public documentation examples as appropriate. Record
whether the discovery predicate compiles or executes checks; `cargo check` does
not run tests. `cargo-msrv verify` confirms the selected candidate against that
same recorded predicate. Verify the release runtime checks on that minimum and
current stable; retain the pinned shell for reproducible development/oracle work.

| Verification layer | Required coverage |
| --- | --- |
| ROOT-free feature matrix | All 16 codec subsets on the declared Linux target, with applicable behavior, disabled-codec errors, and external extension/public API checks |
| Compiler profile | Recorded cargo-msrv discovery/verification, minimum compiler and current stable checks; fresh consumer dependency resolution reported separately from locked evidence |
| Native build profile | Selected bundled libzstd/liblzma versions/features/linking and prerequisites; graph/license and workspace qualification |
| Full interoperability | Complete default profile against pinned ROOT 6.40.04, existing correctness/resource/failure gates, and additional uproot checks where supported |
| Local storage/default configuration | Actual positional I/O, no-clobber races, sync/publication failures, automatic-limit detection/formula/failure, explicit overrides, retained ownership and pressure |
| Performance release gate | Previously agreed measured workloads, approved limits, and fixed regression reference; no invented numeric targets |

Routine Cargo verification does not require CERN ROOT. Native codec build tools
may still be required by enabled features. Pinned-ROOT interoperability is a
separate gate; passing a compiler search is not a format or resource guarantee.
CI scripts and fixture/harness implementation follow separately. Minimal profiles
verify their advertised subset and errors; they do not redefine or waive the
full default-profile milestone acceptance contract.

## Platform support boundary

First release support covers `x86_64-unknown-linux-gnu` after its declared checks
pass. Local regular-file operations retain capability checks for the actual
filesystem/backend: a target triple alone does not establish no-clobber publication
or synchronization. Unsupported requested guarantees remain errors. Other
architectures/operating systems, 32-bit/big-endian execution, and network-filesystem
guarantees are not first-release claims. Checked byte order, `u64` offsets and
conversion to allocation sizes remain required for the supported target as well.

The existing four Nix system definitions are kept; they do not expand the tested
runtime support promise. Future targets require actual build/runtime/oracle and
platform adapter evidence before entering the supported matrix.

## Existing contracts

The [architecture](module-interfaces.md), [compatibility corpus](milestone-one-compatibility.md),
[pipeline](ttree-pipeline.md), [local I/O](local-io-contracts.md),
[writer lifecycle](new-file-writing.md), and [acceptance gates](acceptance-gates.md)
remain authoritative. Library maturity and Rust versus native implementation do
not waive correctness, actual format framing, integrity checks, or declared
workspace admission/accounting. A bounded output buffer alone does not account
for a library's decoder dictionary or private scratch allocations.

## Supporting investigation

- [Toolchain and platform facts](../research/initial-toolchain-platform-support.md).
- [Compression dependency and workspace facts](../research/initial-compression-dependencies.md).

## Compression qualification

The [compression feasibility findings](compression-workspace-feasibility.md)
record the approved concrete profiles, including private allocator-aware native
adapters and maintained liblzma-sys rather than xz2. The prototype is captured
separately; the original shortlist above records the policy session's starting
point, not a requirement to retain a wrapper that cannot expose the needed seam.

[Validate compression backends and bounded workspace with a throwaway prototype](https://github.com/denehoffman/froot/issues/19)
resolved the concrete backend/workspace question with its
[canonical verdict](https://github.com/denehoffman/froot/issues/19#issuecomment-6139692647).
This document settles build/support policy; the qualified pins and their proof
boundaries live in the probe findings. Production implementation and full
verification, including numeric calibration, follow the design decisions.
