# Interoperability checks and performance acceptance gates

Decision ticket: [Define interoperability checks and performance acceptance gates](https://github.com/denehoffman/froot/issues/11).

The user confirmed the shared understanding and approved updating, committing,
and pushing these documents on 2026-10-12. The canonical decision is the
[resolution comment](https://github.com/denehoffman/froot/issues/11#issuecomment-6126052595).
This document specifies validation and calibration work for implementation. It
adds no fixtures, test harness, benchmarks, measured results, or already-calibrated
numeric limits.

## Release contract

Correctness, interoperability, and declared resource contracts are hard release
gates. Every admitted feature needs compatibility-corpus evidence, including its
errors and actual stored representations. A froot-only round trip is insufficient
independent evidence.

For **0.1.0**, controlled performance calibration is deferred. The release
makes no throughput or peak-RSS guarantees. Memory admission and failure
behavior remain part of the correctness checks above. Local benchmarks
can guide optimization without establishing release thresholds.

The full TTree and RNTuple performance milestones remain open. To complete
them, calibrate representative workloads on a controlled machine, review
the evidence and approve per-profile throughput and memory limits.
[Calibration status and outstanding work](../research/release-qualification.md#performance-status)

Later regressions are checked against a fixed, approved froot reference as well
as the approved release limits. Comparing only against the previous commit can
miss accumulated slowdowns. Changing the reference, weakening a limit, or
changing the work measured requires explicit review rather than silently making
a failing release pass.

## Correctness and independent interoperability

The [milestone-one compatibility contract](milestone-one-compatibility.md)
defines the feature boundary, fixture families, pinned producer, manifests, and
deferred features. Keep that coverage rather than replacing it with one large
benchmark file. Small committed fixtures have generator/dictionary sources,
integrity hashes, observed layouts, on-file class inventories, and expected
values. Large workloads and large-offset files are generated on demand.

| Check | Required evidence |
| --- | --- |
| Valid reads | Exact integer/byte contents and ordinary floating-point bits, including signed zero, infinities, and NaNs; source schema and class/version identity; declared conversion behavior |
| Collections | Fixed/count dimensions, shared structural dependencies, empty/changing lengths, actual clones-array layouts, sparse objectwise holes and serialized extent |
| Batch access | Equivalent results across valid batch partitions, typed/dynamic views, full and supported projected reads; differing basket boundaries and final partial batches |
| Class interpretation | Automatic classes, nested/base version dispatch, explicit custom codecs for both test versions, representation-specific capabilities, ambiguity and unsupported-version errors |
| Metadata | Owner scopes, absent versus empty UserInfo, order/options, supported aliases, unavailable-object behavior, named objects, literal names/titles, key cycles, and semantic copying |
| File mechanics | Actual compression blocks, record-specific address widths, generated large seeks, multiple directories/trees, and finalized bookkeeping |
| Writer output | All successfully appended events, fixed output schemas and selected class targets, empty datasets, final partial baskets, supported metadata, and independent reopen |
| Unsupported/malformed inputs | Contextual errors, safe ranges/counts, no panics or fabricated values, and usable unrelated supported projections where structural dependencies permit them |

ROOT readback is mandatory for valid producer fixtures and finalized froot
output. Verify values, admitted class/schema identity, collection structure, and
metadata. Use a fresh or correctly reset ROOT object context for sparse clones
arrays. Different baskets, compression placement, timestamps, and UUIDs do not
make semantically equivalent output incorrect; byte identity is not the gate.

Uproot is an additional independent check for operations and representations it
supports. Record unavailable checks and their reason. Its lack of a capability
does not waive the corresponding froot/ROOT check. The integrated corpus includes
the agreed RDataFrame TTree producer/consumer workflow; RDataFrame remains a
processing interface rather than a separate file format.

## Failure and resource contracts

Exercise failures through existing byte-source, destination, codec, and
filesystem boundaries. Use internal seams where necessary to control publication
and synchronization. Tests assert observable contracts; they do not require new
public traits solely for testing or mirror private implementation steps.

| Boundary | Required behavior |
| --- | --- |
| Range reads | Truncation/short reads, I/O errors, invalid ranges and arithmetic overflow fail safely; failed reads do not publish a partially decoded batch |
| Prepared interpretation | Unsupported dependencies, ambiguous class dispatch, invalid counts/offsets/validity/reference contexts, and codec failures identify the affected work |
| Reader cancellation | Cancellation is observed between synchronous operations; earlier completed batches remain valid; cancelled pending work is not published afterward |
| Writer preflight | Rejected input before state/output mutation leaves the writer usable |
| Writer after mutation | Partial writes, codec failures, resource exhaustion, or cancellation after work begins leave Failed state; further format emission and blind whole-append retries are rejected |
| Flush and finish | Flush keeps an open writer and is not a readback checkpoint; finish emits required metadata and reports its completed stages |
| Publication | Concurrently created targets are not clobbered by the default policy; the final path is published only after finalization; unsupported guarantees fail explicitly |
| Sync and cleanup | Post-publication sync failure reports the visible finalized target; cancellation/cleanup never removes that target; supplied destinations retain documented partial bytes |

Validate file-derived sizes, ranges, and checked arithmetic before oversized
allocation or work wherever possible. Exercise small budgets, oversized events,
high collection counts, large metadata/index inventories, codec/compression
working storage, and finalization work. Work that cannot fit fails explicitly
rather than silently increasing the limit. Reservations, spilling, and oversized-
entry admission belong to the pipeline decision; its policy must satisfy these
checks.

Measure froot-accounted storage directly against the declared budget boundary.
Include every allocation category that contract admits, especially growing
metadata and retained internal buffers. Document caller-owned input/output,
destination storage, runtime, and other exclusions. Exercise callers retaining
earlier immutable batches to verify documented ownership and budget behavior.
Do not claim the library bounds arbitrary caller retention.

Measure process peak RSS separately. An allocation-budget assertion does not
prove an RSS limit, and an RSS observation does not prove internal accounting
correctness. Controlled profiles cover ordinary consume-and-release operation
and explicitly declared retention scenarios.

## Generated and mutated inputs

Use reproducible seeded generation to exercise admitted logical shapes/values,
varying collection lengths, projections, and batch partitions. Check typed/dynamic
agreement and equivalent values under those variations. Use ROOT to independently
check selected valid generated cases; ROOT need not run for every iteration.

Mutate producer-backed files to exercise truncated framing, inconsistent counts,
offset/range overflow, invalid reference contexts, unsupported encodings, and
version dispatch. Record base fixture, seed, and mutation. Apply bounded time/
resource limits so hostile inputs produce controlled errors rather than panics,
unbounded allocation, or hangs. Malformed inputs need not survive ROOT readback.
Minimize failures and preserve them as regression cases.

Generation and fuzzing supplement the diagnostic corpus. A compact reduction
used to qualify benchmark work does not replace exact fixture assertions or
independent writer readback.

## Validation tiers

| Tier | Scope and gate |
| --- | --- |
| Routine Rust checks | Fast ROOT-free checks against committed fixtures, mappings, lifecycle errors, accounting, and bounded generated/mutated inputs |
| Changes affecting I/O behavior | Mandatory pinned-ROOT interoperability covering affected read/write/schema/metadata behavior, alongside routine checks |
| 0.1.0 release candidate | Full admitted corpus, independent finalized-output readback and resource and failure contracts |
| Full TTree and RNTuple qualification | Release candidate checks plus approved controlled-machine performance profiles |
| Shared-runner performance | Informative timings and diagnostics; noisy runner timing alone is not a release pass/fail condition |

Build-system details and CI jobs follow implementation. These tiers are required
evidence, not claims that tests already exist. Shared-runner correctness failures
remain failures even though its performance timings are informative.

## Performance workload matrix

Bulk column/batch access is primary. Include startup-sensitive small files and
sustained workloads large enough to expose repeated basket decoding, incremental
output, and index growth. Exact sizes, batching, and budgets are recorded in the
calibrated profiles after the pipeline policy is selected.

| Family | Profiles |
| --- | --- |
| Primitives and arrays | Full scans, narrow projections with counter/dimension dependencies, and incremental new-file writes |
| Jagged data | Varying lengths and empty events, projected/full reads, and writes with explicit compatible schemas |
| TLorentzVector | Actual split/unsplit sources and vector collections; relevant member projections; admitted writer targets |
| TClonesArray | Actual dense objectwise/memberwise/split reads and sparse objectwise reads; initial objectwise writing |
| Automatic/custom classes | Inherited/nested metadata-driven classes and explicit versioned codecs, with verified transport capabilities |
| Metadata | UserInfo and named-object load/copy/write, directories/cycles, and growing inventories; objects/operations rather than invented event counts |
| Mixed workflow | Projected event batches plus collections and owner metadata, followed by equivalent finalized new-file output |

Track owned-object materialization separately from borrowed bulk access. If a
profile requests owned rows, every comparator performs equivalent materialization.
Profiles name event ranges, selected values, structural dependencies, source
encoding, and output requirements. Not every family has every baseline capability,
and not every read representation is a writer target.

## Fair comparison and timing

Use compiled ROOT paths and appropriate uproot array/batch operations for the
same work. Consume selected values observably inside the timed read scan.
Advancing a ROOT entry cursor or calling RDataFrame Count does not establish
decoding of requested object members. State and verify a common reduction/result
before accepting a timing.

Primary file-operation timing includes open/preparation and the complete scan
through consumption of the last requested value, or writer setup through finish
at the declared completion level. Separate startup, steady-state decode/encode,
owned materialization, and finalization measurements explain costs; they do not
replace the end-to-end result. State whether process launch, runtime imports,
JIT, input generation, and teardown are included. Generated input preparation
is a distinct recorded cost, not an unannounced advantage for one writer.

Verify writer output independently after timing, including values, metadata,
schema/class targets, and finalization. Wrong or incomplete results invalidate
timing rather than counting as a fast run. Associate output/readback evidence
with its measured trial.

Match relevant completion guarantees. Ordinary local ROOT Write/Close can perform
implicit file synchronization. Comparing that endpoint with acceptance-only
append or buffered flush is unequal work. Use an equivalent froot file-sync
profile or explicitly report non-comparable endpoints. Path publication and
directory synchronization are additional declared costs; file sync alone is
not durable publication.

For uproot TTree writing, explicitly use its TTree path: array assignment creates
RNTuple in the researched version. Compare only schemas/object representations
it supports. Report unsupported operations as not comparable with a reason,
not zero throughput or a froot win.

Record software/build versions and flags, threads/executors, library caches and
learning behavior, batch sizes, compression/levels, basket/cluster settings,
durability, storage, and selected values. Equal nominal cache or batch numbers
do not imply equal memory use. Uproot's byte-based step estimate is not a hard
RAM cap. Disclose differing defaults or unavoidable format behavior and qualify
the comparison.

## Metrics and reproducible calibration

Report elapsed time and events/objects per second. Logical-data throughput uses
a documented byte count for requested values, stating treatment of variable
payloads and structural information. Report compressed/uncompressed basket bytes,
bytes fetched/requested through the source API, or storage-layer I/O separately
where available. These quantities are not interchangeable. Label MB as 1,000,000
bytes and MiB as 1,048,576 bytes; do not mix units in ratios.

Collect process peak RSS in a fresh measurement process for each trial, with
runtime/setup costs included or explicitly scoped. Linux ru_maxrss is a lifetime
high-water value in KiB and survives exec; subtracting before/after values does
not yield a section's peak. Avoid inheriting an already high peak from a wrapper
and record measurement tooling. Report accounted froot peak storage and its
exclusions independently from process RSS.

A fresh process does not establish a cold OS page cache. Name each cache profile,
its preparation/observation procedure, and limitations. Control library caches
separately from OS/storage caches. Do not label an unverified run as cold or
change system cache settings implicitly during normal testing.

Calibration begins with at least seven fresh-process measured trials for each
required profile/configuration. Alternate comparison order, keeping equivalent
cache preparation. Record every sample, median, spread, errors, and invalid/
excluded trials with reasons. Unstable results are inconclusive: investigate and
repeat under controlled conditions rather than picking a favorable sample.

The calibration artifact records:

- froot/reference commit, ROOT/uproot versions, compiler/runtime/dependency
  versions, build flags, and machine/OS/storage configuration;
- fixture/generator identity and hashes, sizes, schemas/encodings, event range,
  projection, consumed result, and output-validation evidence;
- profile settings, timing boundaries, cache procedure, accounting boundary,
  RSS tooling, and all trial data;
- proposed per-profile elapsed/throughput limits, accounted-storage and RSS
  limits, reference-relative regression limits, and variability/retest rules.

Review and approve this artifact before freezing release limits. Later controlled
runs compare the same work against the approved fixed reference and limits.
Reference measurements need comparable conditions; rerun the reference where
environmental differences invalidate stored measurements. A changed machine,
toolchain, fixture, or profile needs reviewed recalibration, not comparison of
unlike results. Preserve earlier profiles/results and reasons for approved updates.

## Follow-on decisions

The pipeline must choose accounting, reservations/spilling, oversized-entry
handling, and batching/execution settings satisfying these gates. The prototype
tests ergonomic contracts, not performance claims. RNTuple adds format-specific
corpus and workload profiles under its later milestone. Broader platform/build
packaging choices follow the module/release design.

The measurement rules apply when controlled calibration resumes.

## Related decisions

- [Acceptance measurement facts](../research/acceptance-measurement-facts.md).
- [Milestone-one compatibility](milestone-one-compatibility.md).
- [Local I/O contracts](local-io-contracts.md).
- [Projected batch access](projected-batch-access.md).
- [Streamer contracts](streamer-codecs.md).
- [New-file writer lifecycle](new-file-writing.md).
- [Metadata access](metadata-access.md).
- Pipeline requirements: [Choose the bounded-memory TTree reading and writing pipeline](https://github.com/denehoffman/froot/issues/12).
- Prototype evidence: [Validate batch and streamer ergonomics with a throwaway prototype](https://github.com/denehoffman/froot/issues/13).
- RNTuple follow-on: [Define the RNTuple milestone and format-specific design boundaries](https://github.com/denehoffman/froot/issues/14).
