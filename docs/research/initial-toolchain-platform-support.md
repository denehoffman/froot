# Initial toolchain and platform support facts

Research date: 2026-10-12. This note supports [Define initial crate features,
dependencies, toolchain, and platform support](https://github.com/denehoffman/froot/issues/18).
It records read-only observations and primary-source constraints, not a chosen
support policy or a verified minimum compiler for an implementation that does
not yet exist. No toolchains, dependencies, production code, or CI were added.

## Local evidence

| Observation | Result | Evidence |
| --- | --- | --- |
| Manifest | Edition 2024, no `rust-version`, no dependencies/features | [Cargo.toml](../../Cargo.toml) |
| Pinned development shell | rustc 1.98.1; `cargo -V` reports 1.98.0; ROOT 6.40.04 | `direnv exec .`: compiler/version commands on this date |
| Actual shell target | `x86_64-unknown-linux-gnu`, 64-bit pointers, little endian | `rustc -Vv`, `rustc --print cfg` inside direnv |
| Outside direnv | rustc/Cargo 1.99.0-nightly; rustup `stable` is 1.95.0 | Outside-shell version commands; neither is the pinned development compiler |
| Installed numbered toolchains | 1.88.0, 1.89.0, 1.90.0, 1.91.1; no 1.85.0 | `rustup show`; 1.88.0 was queried, not installed |
| Installed nightly target libraries | x86_64 Linux GNU, aarch64 Darwin, x86_64 Windows GNU | `rustup show`; library presence does not establish linking or execution |
| Configured Nix systems | x86_64/aarch64 Linux and x86_64/aarch64 Darwin | [flake.nix](../../flake.nix) defines outputs for four systems |
| Pinned nixpkgs | `6510408d147d8c5e6d76043e899e9251756f6a75` | [flake.lock](../../flake.lock) |
| Workspace filesystem | ext4, Linux kernel 6.18.54, writable mount | `findmnt -T /home/dene/research/froot`, `uname -srm` |

The shell commands were successful. No new cross-target build, ROOT oracle,
publication race test, or crash-durability test was run. The existing feasibility
notes give Linux prototype evidence, not release validation of the future crate.
The four Nix output definitions are configuration, not proof that their packages
and ROOT development shells build or work on each system.

## Compiler floor and Cargo behavior

Rust 1.85.0 stabilized edition 2024: it is the edition's compiler floor, not
evidence that future froot code, dependencies, examples, or features work there.
[Rust release announcement](https://blog.rust-lang.org/2025/02/20/Rust-1.85.0/).

`rust-version` declares a package's supported toolchain floor. Cargo rejects
older versions unless explicitly overridden. Its support expectations include
all functionality/features and actual verification. Thus selecting a floor
requires a build/test matrix over the implemented release profile; the local
1.98.1 compiler does not itself dictate that floor.
[Cargo Rust version](https://doc.rust-lang.org/cargo/reference/rust-version.html).

Edition 2024 implies resolver 3 and Rust-version-aware fallback selection. The
resolver setting belongs to the root workspace; dependencies cannot impose it
on their consumers, and virtual workspaces need an explicit setting. Fallback
prefers compatible dependencies but can select an incompatible version when the
requirements admit no compatible one. A lockfile prioritizes previously resolved
versions; it is not a universal downstream dependency guarantee. Verification
must therefore cover the intended compiler and dependency resolution, rather
than infer compatibility from the manifest field alone.
[Edition resolver](https://doc.rust-lang.org/edition-guide/rust-2024/cargo-resolver.html),
[Cargo resolver](https://doc.rust-lang.org/cargo/reference/resolver.html#rust-version).

Cargo unifies dependency features by taking their union. Optional features should
add functionality: one dependent enabling a feature can activate it for another
dependent. Disabling defaults on one edge cannot guarantee another edge will not
enable them. A deliberately minimal profile needs a separate build invocation;
an all-features build alone does not verify it.
[Cargo features](https://doc.rust-lang.org/cargo/reference/features.html#feature-unification).

## Installed cargo-msrv and a reproducible discovery process

Following the user's request to derive the minimum with the installed tool,
read-only checks found `/home/dene/.cargo/bin/cargo-msrv`, version **0.19.3**, both
inside and outside direnv. Its top-level, `find`, and `verify` help were inspected.
No actual search, verification build, installation, or toolchain download was
performed in this design session.

`find` searches toolchains; its default predicate is `cargo check`, with binary
search by default. A custom command after `--` runs through `rustup run` for each
candidate. `verify` checks a declared minimum or an explicit `--rust-version`;
passing verification establishes compatibility at that version, rather than
establishing the earliest version. Rustup is required; missing candidate
toolchains can require installation. Therefore the installed command does not
mean every candidate compiler is already present.
[Maintainer README](https://github.com/foresterre/cargo-msrv#usage),
[find documentation](https://foresterre.github.io/cargo-msrv/commands/find.html),
[verify documentation](https://foresterre.github.io/cargo-msrv/commands/verify.html).

Installed help adds important operational details: `--features`, `--all-features`,
and `--no-default-features` only affect the default predicate. When supplying a
custom verifier, include Cargo feature flags in that command or script itself.
`--skip-unavailable-toolchains` can mistake network/installation failure for
compiler incompatibility; avoid using it to substantiate a minimum. Search
normally considers the latest patch per minor release: use
`--include-all-patch-releases` if the recorded claim distinguishes, for example,
1.85.0 from a later 1.85 patch. Explicit bounds make the search domain reproducible.
[find documentation](https://foresterre.github.io/cargo-msrv/commands/find.html),
local `cargo msrv find --help` and `cargo msrv verify --help` for version 0.19.3.

For the future implemented release profile, record the source revision, manifest
and lockfile, cargo-msrv version, toolchain releases/search bounds, build target,
Cargo configuration, environment and exact verifier. Freeze dependency versions
with `--locked`; do not remove the lockfile during that discovery run. An example
compilation predicate is `cargo check --locked --all-targets --all-features`; a
matrix verifier must separately check default and any promised minimal feature
profile. Set the Cargo build target explicitly inside a custom predicate: the
tool's toolchain-selection option is not evidence of cross-target runtime
execution. Treat missing tools, linker/setup failures and unavailable downloads
as inconclusive infrastructure failures, not a measured language floor.

Discover the minimum against that recorded predicate, retain its diagnostics and
machine-readable output, verify the candidate again with the same predicate,
and confirm the lower boundary within the declared search domain. The edition
floor may bound the search at 1.85.0 without hand-selecting froot's result. Binary
search relies on compatibility behaving monotonically; investigate unusual
failures or toolchain regressions rather than silently asserting a global
minimum. Future manifest publication should record the measured result only
after the promised profiles are verified. A pinned dependency result is distinct
from a refreshed consumer-resolution check and both should be identified.
[find documentation](https://foresterre.github.io/cargo-msrv/commands/find.html),
[Cargo lock/resolution behavior](https://doc.rust-lang.org/cargo/reference/resolver.html#lock-file).

`cargo check`, even with all targets, does not run tests or ROOT interoperability
oracles. A custom verifier can run tests, but the tool only measures that chosen
predicate and environment. Complete release support still needs the declared
feature/target runtime matrix and separate pinned-ROOT interoperability gates.
Searching today's empty starter would measure the starter and its manifest,
rather than establish the minimum for the future implementation.
[Maintainer README](https://github.com/foresterre/cargo-msrv#usage),
[agreed verification contracts](../design/module-interfaces.md).

## Storage capabilities are separate from a target triple

Unix `FileExt::read_at` does not move the cursor; Windows `seek_read` does. Both
can return short reads. File clones share state. None of these facts prevents
the agreed range-source contract: an adapter must complete the requested range
or error, and any cursor fallback must serialize the whole seek/read loop across
every alias. Native target support alone does not verify the adapter's concurrent
correctness. The existing [positioned-I/O research](local-io-contract-facts.md)
also cross-checks the pinned Rust series against official source.
[Unix FileExt](https://doc.rust-lang.org/std/os/unix/fs/trait.FileExt.html),
[Windows FileExt](https://doc.rust-lang.org/std/os/windows/fs/trait.FileExt.html),
[File cloning](https://doc.rust-lang.org/std/fs/struct.File.html#method.try_clone).

`create_new(true)` atomically refuses an existing path. It is useful for private
staging creation; directly creating the final path would expose incomplete output
and would not satisfy the agreed publication lifecycle. Generic `std::fs::rename`
replaces an existing destination and cannot establish race-safe no-clobber by an
earlier existence check. Linux `renameat2(RENAME_NOREPLACE)` offers refusal at the
publication operation but requires filesystem support; the documented ext4
support and current host are prerequisites, not tests of froot's future adapter.
[OpenOptions](https://doc.rust-lang.org/std/fs/struct.OpenOptions.html#method.create_new),
[Rust rename](https://doc.rust-lang.org/std/fs/fn.rename.html),
[Linux rename manual](https://man7.org/linux/man-pages/man2/rename.2.html).

`File::sync_all` requests file content/metadata synchronization; generic flushing
does not give that guarantee. On Linux, syncing the file does not necessarily
persist its containing directory entry: directory synchronization is separate.
Neither operation means every filesystem, mount, or storage stack supports every
requested guarantee. Supplied `Write + Seek` destinations need an explicit
durability capability, and unsupported requests must remain explicit errors as
already decided. A publication followed by synchronization failure must report
that visibility has already changed.
[File synchronization](https://doc.rust-lang.org/std/fs/struct.File.html#method.sync_all),
[Linux fsync manual](https://man7.org/linux/man-pages/man2/fsync.2.html),
[agreed writer lifecycle](../design/new-file-writing.md).

## Linux facts for the requested automatic memory default

The user requests an automatic default of eight GB, capped at 80% of total RAM.
The subsequently accepted units, container/failure policy, and override behavior
are recorded in the [release profile](../design/initial-release-profile.md).
The arithmetic shape is
`min(eight-unit bytes, floor(4 * detected_capacity / 5))`, using overflow-safe
integer arithmetic. This chooses an accounting limit; it does not allocate that
much memory or change the already agreed file-owner accounting scope.

Linux `/proc/meminfo` reports `MemTotal` as total usable physical RAM, excluding
some reservations and kernel code. `MemFree` and `MemAvailable` describe other,
time-varying quantities. `sysinfo.totalram * sysinfo.mem_unit` is another route to
usable memory bytes; checked multiplication is required. Physical totals alone
do not identify a process's applicable cgroup limit.
[Kernel proc documentation](https://docs.kernel.org/filesystems/proc.html#meminfo),
[sysinfo manual](https://man7.org/linux/man-pages/man2/sysinfo.2.html).

In cgroup v2, `memory.max` is a hard memory ceiling expressed in bytes, or `max`
for no limit at that node. Non-root cgroups expose the file; the real root need
not. Parent restrictions cannot be overridden by a descendant's larger limit
or `max`. Inferring a detectable capacity from the minimum of physical RAM and
finite applicable ancestor limits therefore avoids using host RAM when a visible
container limit is smaller. `memory.high` is a separate throttling boundary;
swap has separate controls and should not be silently counted as physical RAM.
No current/free-memory tuning follows from these facts.
[Kernel cgroup v2 documentation](https://docs.kernel.org/admin-guide/cgroup-v2.html#memory).

For v1, identify the hierarchy carrying the memory controller, then inspect
`memory.limit_in_bytes` and applicable ancestors. Modern hierarchical accounting
is enabled by default. `memory.stat`'s `hierarchical_memory_limit` is especially
useful: Linux 6.18 computes it from the minimum across kernel ancestors, rather
than requiring the caller to traverse all their directories. Unlimited reset
input is `-1`, but readback can be a very large numeric page-counter maximum;
do not recognize unlimited solely by testing for a literal `-1`. Clamping any
positive reported ceiling to physical RAM avoids treating that sentinel as
additional capacity. Older-kernel hierarchy configurations remain a compatibility
consideration.
[Kernel v1 documentation](https://docs.kernel.org/admin-guide/cgroup-v1/memory.html),
[Linux 6.18 hierarchical limit calculation](https://github.com/torvalds/linux/blob/v6.18/mm/memcontrol-v1.c#L1784-L1793),
[Linux 6.18 counter maximum](https://github.com/torvalds/linux/blob/v6.18/include/linux/page_counter.h#L41-L55).

Locate the process's cgroup using `/proc/self/cgroup` and its controller mounts
using `/proc/self/mountinfo`. The latter distinguishes filesystem root from mount
point, including bind/subtree mounts. A fixed `/sys/fs/cgroup` plus the membership
string is not a general mount-namespace algorithm. Cgroup namespaces virtualize
membership paths and can hide ancestors above their root; visible v2 `max` values
then do not prove that hidden ancestors impose no ceiling. Missing/unreadable
non-root controls, ambiguous mappings, process migration and changes during
sampling must not be confused with an affirmative unlimited result.
[Mountinfo manual](https://man7.org/linux/man-pages/man5/proc_pid_mountinfo.5.html),
[Cgroup namespace manual](https://man7.org/linux/man-pages/man7/cgroup_namespaces.7.html).

Read-only observations on this date found `MemTotal: 131851552 kB`, or
**135,015,989,248 bytes**, and cgroup v2 mounted at `/sys/fs/cgroup` with mount root
`/`. All five visible non-root levels, including the process leaf, reported
`memory.max` as `max`; the real root exposed no `memory.max`. This supports an uncapped-by-
visible-cgroups calculation on this host, not universal container detection.
Either eight-decimal-GB or eight-GiB would be below 80% of this observed RAM.

If total RAM or relevant ceilings cannot be determined reliably, no positive
fixed fallback can establish the requested 80% relationship for an unknown
machine/container. A candidate failure policy is to report why automatic
detection is unavailable and require an explicit byte limit. A best-effort
fallback is also a possible policy, but must identify its weaker guarantee;
missing information must not silently mean unlimited. The detector can document
that it uses discoverable capacity at construction and cannot prove absence of
hidden constraints or future administrative changes. These alternatives need
human confirmation; the release profile now records that confirmation. No
detector or runtime implementation is supplied by this research note.

## Policy candidates and validation requirements

An evidence-grounded starting candidate is full runtime/oracle coverage on
`x86_64-unknown-linux-gnu`, with other triples explicitly provisional until their
builds and relevant behavior run. Broader first-release support is possible, but
requires additional runners and adapter capability evidence. Rust's own target
tiers describe Rust project guarantees; they are not froot's guarantees.
[Rust target support](https://doc.rust-lang.org/rustc/platform-support.html).

The observed host is 64-bit/little-endian. A proposed initial restriction to that
host class must be an explicit policy; conversely, byte-order-aware format design
and `u64` file offsets alone do not prove big-endian or 32-bit support. Individual
allocation sizes still need checked conversion to `usize`. Preserve those
checks even if the initial release only supports 64-bit targets.
[agreed source arithmetic](../design/local-io-contracts.md),
[shared module contracts](../design/module-interfaces.md).

Before claiming a release profile, verify its ordinary ROOT-free Cargo build,
minimal/default/all-feature builds as applicable, its declared minimum compiler
and development compiler, and actual runtime behavior on each supported target.
Run the pinned ROOT oracle separately for interoperability; supplying ROOT in the
development shell does not require it in froot's runtime build. Path tests must
cover destination races, same-filesystem staging, requested synchronization,
permission/failure handling, and already-published failure reporting. Local
regular-file support should not implicitly promise network-filesystem semantics,
32-bit/big-endian support, or every OS's durable publication capability. These
are recommendations for deciding and verifying policy, not completed checks.
