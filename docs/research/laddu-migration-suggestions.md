# froot migration gaps and proposed fixes for laddu

A read-only pilot is feasible on x86-64 Linux for files produced by ROOT 6.40.04. A
default switch in `laddu` needs two library changes first. `froot` needs to read
historical TTrees, including files already produced by `laddu` , and it needs a public
writer that accepts new, independent scalar branches from caller-owned batches.
Full-codec coexistence, platform qualification, and release packaging govern how those
changes can reach users.

This note is based on `froot` `cfb5e65` and `laddu` `d204a7a2` , which uses `oxyroot`
0.1.25. The adjacent GlueX requirements cover production object branches, counted
arrays, and UserInfo in more depth. The project status also records probe results for
historical polarization histograms. Work on shared historical wire layouts and tree
declarations can serve both consumers.
[GlueX requirements](gluex-backend-requirements.md) · [Project status](../../STATUS.md)
· [laddu investigation](/tmp/laddu-froot-migration/docs/development/froot-migration.md)

## 1. Read historical ROOT containers and TTree metadata

**Observed.** The container reader accepts file versions `64004` and `1064004` , the
narrow- and wide-offset forms of ROOT 6.40.04. `froot` opened a native 6.40.04 TTree and
decoded a nonzero entry range with both float widths and all eight integer types. It
rejected a TTree written by `laddu::RootSink` (`63002`), a local AmpTools fixture
(`63006`), and a native ROOT 6.40.00 fixture (`64000`) at file open. In a diagnostic
that changed the file-version integer only in memory, the 6.40.00 sample reached TTree
metadata with 129 entries. The two 6.30 samples reached an unsupported metadata class
version. The older `oxyroot` writer emits `TAttMarker` v2 while the current TTree parser
expects v3, which is one concrete layout to investigate. Confirm the failing class and
offset for each fixture before changing its decoder.
[Header parser](../../src/container.rs#L45) ·
[TTree metadata parser](../../src/ttree.rs#L181) ·
[Diagnostic output](/tmp/laddu-froot-proof/legacy-diagnostic.log)

**Suggested implementation.** Qualify original files from each producer. Start with a
small `63002` flat tree written by the current `laddu` sink and a native `64000` control
generated from the same schema as a `64004` fixture. Store each fixture's producer
command or pinned source, hash, stored file version, key and branch inventory, and
independently verified expected values. Add `63006` , the native GlueX file versions,
and a representative uproot file as the corpus expands. Share the GlueX specimens where
they exercise the same encoded layout.

Separate the container's offset width and directory-key framing from each payload
class's wire version. Add bounded class-version dispatch at the smallest parser that
owns the record. Record version-dependent fields, frame lengths, and any defaulted
values. Preserve range and count checks before allocations and keep diagnostics
distinguishable by file, tree, class/version, and byte position when available. Treat
header-edited samples as diagnostic input. Run acceptance against the unmodified
producer files. [ROOT compatibility design](../design/milestone-one-compatibility.md) ·
[TTree wire constraints](ttree-wire-constraints.md)

**Acceptance.** Discover keys and entries, resolve exact branch types, and decode the
fixture from start to finish and at a late entry range. Assert signed and unsigned
extrema, mixed float widths, stable ordering, empty trees, and absent optional fields
where the consumer permits them. Exercise narrow and wide offsets, applicable codec
paths, and malformed lengths, truncation, and unknown versions. Keep the existing
6.40.04 correctness corpus passing.

## 2. Write an independent scalar branch per input column

**Observed.** The public synthetic TTree targets declare one scalar branch, one branch
holding multiple leaves, or an encoded object branch. `laddu` needs a single TTree with
independently addressable branches for each four-momentum component, scalar, typed
integer, and optional weight. `froot` already serialized 15 independent branches using
the skim writer. CERN ROOT 6.40.04 reopened both the seven-row and zero-row skims and a
synthetic one-branch `u64` tree. The multibranch skim accepts reader-origin `ScanRow`
values. A generator or a transformed `laddu` batch has its own columns and no source row
to append. [Public writer targets](../../src/writer/multi.rs#L52) ·
[Schema-derived target](../../src/writer/multi.rs#L449) ·
[Skim append internals](../../src/writer/counted/skim.rs#L304) ·
[ROOT readback](/tmp/laddu-froot-proof/data/readback.log)

**Suggested implementation.** Add a tree declaration with an ordered collection of
literal branch names and exact primitive types. Pair it with a synchronous append that
takes aligned borrowed typed columns and a row count, using a dataset handle and the
existing writer-input conventions where practical. Prototype this through both
`MultiFileWriter` and `PathWriter` . Reuse the skim target's multibranch metadata and
basket machinery so the same independent-branch layout can be produced from either
source. A scalar-only first increment serves `laddu` and scalar FSRoot output. Counted
branches with a shared counter can extend the declaration later for AmpTools.

Validate dataset ownership, unique names, branch identity or positional order, exact
primitive types, and uniform column lengths before accepting rows. Keep both float
widths and integer signedness explicit. Preserve the schema for a zero-row tree and
release caller borrows after append returns. Bound temporary storage and retain the
existing distinction between recoverable validation errors and terminal failures after
state or output changed. Leave a declared zero-branch tree as an explicit contract
decision if a consumer needs it.
[Writer lifecycle and accounting](../design/new-file-writing.md) ·
[Writer input mappings](../book/reference/mappings.md)

**Acceptance.** Write from new arrays, with no source ROOT file, into one named tree.
Verify branch order, independent branch addressability, branch and leaf types, both
float widths, every integer width, IDs beyond floating-point precision, optional
weights, and zero-row output. Read multiple appends across uneven basket boundaries in
CERN ROOT and uproot and verify their event order and values. Cover duplicate names,
wrong handle, missing or short columns, dtype mismatches, and an I/O or cancellation
failure during a late append. On a path-based write, finalization and publication must
preserve any prior file when a failure occurs before publication.

**Output version decision.** In the probe, `oxyroot` rejected the modern native files
and the `froot` skim at `TStreamerInfo` v10, above its expected v9. Decide which older
readers users still need before promising backward-readable output. If that
compatibility is required, evaluate a separately qualified legacy writer profile after
measuring the actual class differences, or retain the existing writer for that workflow.
A legacy file-header integer alone cannot establish a legacy output profile.
[Writer wire contract](../design/new-file-writing.md) ·
[Cross-reader results](/tmp/laddu-froot-proof/baseline-cross-read.log)

## 3. Expose enough metadata for downstream discovery

**Current gap.** `froot` exposes byte-exact key names, classes and cycles, a logical
schema with shapes and children, and tree-level entry counts. The existing `laddu` Rust
API additionally reports recursive physical branch names, per-branch entries, and type
and interpretation strings. The logical field view is sufficient for the flat read
proof, while physical branch inspection needs a clear source for those extra
diagnostics. Tree and branch entry counts should each come from their respective stored
metadata.

**Suggested implementation.** Preserve the logical schema for projection and expose
checked physical branch descriptors through a read-only inventory if the adapter needs
them. Include literal name, hierarchy, stored type or class information when known, and
stored entries when available. Keep any `oxyroot` -compatible type spelling and text
conversion in the `laddu` adapter. Use the key catalog for discovery, with a documented
order and cycle policy, then open only the chosen input tree. Preserve a useful reason
when a discovered tree or selected field has unsupported storage.
[Container API](../../src/container.rs#L350) ·
[Field handles](../../src/schema.rs#L1052) ·
[Metadata design](../design/metadata-access.md)

**Acceptance.** Compare inventories on a file with non-tree keys before a tree, multiple
TTrees, repeated key cycles, nested branches, and an unsupported field alongside a
supported scalar projection. Verify byte-oriented names and check the adapter's handling
of names that cannot be represented as UTF-8. Compare per-branch entries and diagnostics
with independent ROOT inspection.

## 4. Use range projection and qualify the batch boundary

**Observed.** A prepared projection returned entries `119..126` in batches of 3, 3, and
1 with exact values for ten scalar types. A second probe assembled the projected
four-momenta, mass, weights, and `u64` IDs into public `laddu_data::EventBatch` values.
`froot` file and tree owners are thread-confined, while `laddu` requires sendable
sources, batch iterators, and sinks. `froot` can cap reads by bytes as well as entries.
Its accounting covers file-owned data while adapter copies and queued batches belong to
the caller. [Prepared projection](../../src/ttree/projection.rs#L201) ·
[Resource contract](../book/reference/resources.md) ·
[Batch conversion proof](/tmp/laddu-froot-proof/combined/src/main.rs)

**Suggested integration.** Keep a `froot` reader or writer inside its owning worker and
transfer owned batches or commands on bounded channels. Use the physical schema plan to
select and align fields by position and project directly into the fragment's local entry
interval. Widen floats at the adapter boundary and transfer exact integer columns as
integers. Reassemble smaller batches if the public chunk contract requires it. Attach
file, tree, branch, and entry-window context to errors. Budget the total of
simultaneously open fragments, at least one whole basket per active decode, the
conversion allocation, and queued batches.

**Acceptance.** Cover mixed-precision rows, independent basket boundaries, missing
projected branches, empty ranges, short tails, early consumer drop, cancellation, and
terminal read errors. Compare ordering across globbed files and MPI partitions. Measure
open-to-first-batch time, late-window reads, full-scan throughput, and peak RSS on the
same data and projection, under comparable cache settings. The current upstream
benchmark compares CERN ROOT and uproot and the selected correctness probes did not time
a matched `oxyroot` run. [Projection design](../design/projected-batch-access.md) ·
[Primitive benchmark](../../benchmarks/ttree_primitives/README.md) ·
[Release qualification](release-qualification.md)

## 5. Resolve codec coexistence and dependency distribution

**Observed.** Cargo refused the combined default-feature build. `oxyroot` reaches
`lzma-sys` via `xz2` , and `froot` uses `liblzma-sys` . Both native crates claim the
Cargo link name `lzma` . Running both backends in one executable worked with `froot`
defaults disabled and just `zlib` , `lz4` , and `zstd` enabled. That profile needs an
explicit route for XZ files. The standalone `froot` probe built with all read codecs.
Its Zstandard dependency selected `zstd-sys` 2.1.1, which updated the older version in
the combined lock. The two bundled native codecs require a C toolchain.
[Manifest](../../Cargo.toml) · [Codec guide](../book/guide/README.md#codec-features) ·
[Resolver failure](/tmp/laddu-froot-proof/combined-default.log) ·
[Combined read run](/tmp/laddu-froot-proof/combined-run.log) ·
[Cargo native links rule](https://doc.rust-lang.org/cargo/reference/build-scripts.html#the-links-manifest-key)

**Options.**

- Use the reduced `froot` feature set for an opt-in pilot. Route XZ through `oxyroot` on
  qualified files where that reader works, or return an explicit codec error when
  neither reader can consume the file. An unsupported codec can surface when decoding an
  individual branch basket.
- If both backends must coexist with full codec support, qualify one shared LZMA linkage
  across the dependency graph. Audit the resulting native library version and the exact
  decoder behavior, then re-run codec and external consumer tests. Keep the current
  audited builds until an alternative passes those checks.
- Use separate executables for comparative testing with both default feature sets. This
  gives coverage of each native configuration while a combined production dependency
  graph is unresolved.

**Distribution.** The local checkout advertises path and Git usage and supplies neither
a license file nor manifest license metadata. Record the intended license and source
distribution, then package and verify the intended release against Cargo's registry
requirements if the crate will become a published `laddu` dependency. Use a pinned
revision for local experiments. Test fresh consumers, the supported Rust versions, the
exact features used by downstream, and the combined dependency lock. A path-only or
Git-only dependency cannot satisfy publication on crates.io.
[Installation guide](../book/guide/README.md#installation) ·
[Compiler and dependency qualification](release-qualification.md#compiler-and-dependency-scope)
·
[Cargo dependency locations](https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html#multiple-locations)

## 6. Qualify the target platforms and publication semantics

**Current gap.** The qualified target is x86-64 GNU/Linux. `FileSource` implements
`ByteSource` only on Unix, automatic memory budget detection is Linux-specific, and
`PathWriter` rejects all non-Linux systems. `laddu` also ships Linux aarch64, Windows
x86-64, and Intel and ARM macOS wheels. On Linux, default path publication protects
existing files and stages output until finish. The current `laddu` sink writes directly,
can reopen a destination, and retains an output on abort. That difference affects
callers even when the serialized tree matches. [Local source](../../src/io.rs#L94) ·
[Budget configuration](../../src/capacity.rs#L16) ·
[Path writer](../../src/writer/path.rs#L360) ·
[Local I/O contracts](../design/local-io-contracts.md)

**Suggested implementation.** Qualify Linux aarch64 with the real consumer codec
profiles. For macOS, start with checked file reads and explicit budgets. For Windows,
add a checked local file implementation with exact positional reads or qualify a
serialized seek adapter as an interim approach. Address any compile-time platform call
sites alongside the source implementation. For output, either qualify platform-specific
staging and publication with the existing path API, or let the consumer own portable
staging through the supplied `Write + Seek` interface. Make the replacement policy
explicit and agree on abort behavior with the consumer. Keep publication and
file/directory durability distinguishable on filesystems where the platform supports
different combinations.

**Acceptance.** Use fresh wheel environments without CERN ROOT, exercise a projected
read and multibatch write on each intended target, and run the enabled codec cases. Test
no-clobber and explicit replacement, destination races, canceled and failed finish,
staging cleanup, and the state of the previous destination. Verify promised durability
levels independently of ordinary successful finalization.

## Suggested order of work

| Order | Deliverable | What it enables |
| --- | --- | --- |
| 1 | Retain original fixture bytes and define the legacy flat-tree read profile. In parallel, prototype synthetic scalar declarations and batch append. | Reviewable, independent reader and writer changes |
| 2 | Pilot the Linux reader with `laddu`'s existing sink. Qualify range assembly, exact types, metadata inspection, and the reduced-codec policy. | Read-only use on a stated file profile |
| 3 | Qualify synthetic TTree output in independent readers and decide whether a backward-readable writer is required. | Generated and transformed event output |
| 4 | Settle licensing, distribution, full-codec coexistence or removal of the old dependency, and the target platform matrix. | A release-quality default for downstream users |
| 5 | Compare matched performance, run Rust, Python, and MPI I/O checks, and verify a representative production corpus. | Evidence for switching the default |

The snapshot behind these suggestions passed 8 selected `laddu` ROOT tests and 44
selected `froot` tests across scalar, projection, writer, and path-publication suites.
The temporary probe links are local evidence from the investigation. Add stable fixtures
and matching reader assertions to `froot` as the work lands.
[Focused froot tests](/tmp/laddu-froot-proof/upstream-focused.log) ·
[Fixture verification workflow](../development.md#independent-root-checks)
