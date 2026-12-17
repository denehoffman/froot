# TTree pipeline feasibility — prototype review

Decision ticket: [Validate bounded-memory TTree pipeline feasibility with a throwaway prototype](https://github.com/denehoffman/froot/issues/16).

The user confirmed the findings and approved capture, commits, and one push of
both branches on 2026-10-12. The canonical decision is the
[resolution comment](https://github.com/denehoffman/froot/issues/16#issuecomment-6129588321).
The [primary-source prototype capture](https://github.com/denehoffman/froot/tree/61bad346f3036f896bd72976789fa16d1a14abf3/docs/prototypes/ttree-pipeline-feasibility)
lives on `codex/prototype-ttree-pipeline-feasibility`;
development keeps this verdict and the
[fixed-profile wire research](../research/ttree-finish-probe-facts.md).
The ignored local assets are in `docs/prototypes/ttree-pipeline-feasibility/`.
Prototype code, its sample manifest, HTML, runner, and observed output belong on
the separate capture branch. No production source, Cargo dependencies, or test
suites are changed. The narrow ignore exception is confined to the capture branch;
ordinary git add was used without forcing ignored files.

## Question and verdict

The agreed [bounded-memory TTree pipeline](ttree-pipeline.md) is feasible in
the deliberately narrow cases exercised here. Retain its ownership, admission,
ordered-publication, explicit retry, and no-spill decisions. No policy revision
or silent budget increase was needed to finish the admitted representative output.

This is evidence for charged buffer/reservation behavior and one fixed-profile
writer route. Reader transport and concurrency are modeled. A general metadata
serializer, real codec workspace bounds, and compatibility/performance across
the accepted corpus remain implementation and acceptance work.

## Observations

The runner compiled with Rust **1.98.1** and independently reopened output using
project ROOT **6.40.04** on **2026-10-12**. It regenerates the template and matching
wire manifest in a private scratch directory. The final recorded run used a
21,332-byte bootstrap, a 6,081-byte finish image, and a 512-byte copy buffer.
Bootstrap size/offsets and manifest text length depend on its stored file path.
These are fixture parameters, not library defaults or calibrated thresholds.

| Case | Observed result |
|---|---|
| Unequal counter/x/value boundaries | Compact batches cover `0..4`, `4..8`, `8..12`; counts resolve before child offsets/values. |
| Retained pressure | Under 950 accounted bytes, the third batch cannot fit even after shortening; next unpublished entry remains 8. |
| Shared lifetime and retry | Cloning does not duplicate the charge. Dropping one owner is insufficient; dropping the last first-batch owner allows `8..12`. No published event is skipped or duplicated. |
| Reader destruction | Both remaining batches retain readable storage; release leaves only the 40-byte observed budget-controller allocation. Peak is 936/950. |
| Oversized required unit | A 4,096-byte request is refused under 256 before allocation. Explicitly raising the budget to 4,200 admits it; lowering below live storage is refused. |
| Compact versus pinned bytes | An 8-byte shared view keeps a 256-byte allocation and its header live. After compact copying and releasing the final source owner, only 8 payload bytes remain, plus the controller. |
| Buffer growth | An existing 64-byte buffer and its proposed 128-byte replacement cannot coexist under 192 with the controller. Refusal preserves existing data. |
| Protected earliest job | Two reserved jobs peak at 360/400. Another speculative job is refused. Job 1 completes first and stays queued/charged; job 0 can finish and publication proceeds `[0,1]`. |
| Cancellation | An already-running modeled job may complete; its result is discarded, with no new publication and release to the controller baseline. |
| Full Rust output | 61 events, x/y basket counts 16/13, four-/five-row targets. Accounted peak 8,598/20,000; ROOT reads all values and validates indexes/totals/EOF. |
| Known writer growth refusal | Next event rejected with entry count unchanged at 32. Peak 8,118/8,214; accepted prefix finishes with 8/7 baskets and passes the same ROOT readback. |
| Error after output mutation | Injected partial bytes make the writer Failed. Further append and terminal finish reject; owned charged storage is released. |

The tight writer budget is explicitly defined as its observed initialization
peak plus 128 bytes. Its next x-index growth needs a 384-byte replacement while
old indexes, pending payload, manifest, and reserved finish image remain live.
It is intentionally a refusal scenario, not a selected production limit. Both
branch allocations are admitted before accepting another event. Pending branch
buffers grow as rows arrive rather than reserving full targets at open.

## Actual ROOT serialization evidence

Rust constructs new raw primitive TBasket records, including keys, fresh seeks,
entry counts, and big-endian x/y values. It keeps padded Rust index-vector
capacities in RAM and records real emitted lengths/seeks/entry boundaries.
Partial final baskets already have admitted index capacity.

The ROOT-produced bootstrap contains a fixed schema, class maps, StreamerInfo,
directory keys, and 128 index slots per branch. Full-array serialized sentinels
identify the annotation sites. Rust copies the bootstrap to a new output and
patches an unchanged-size tree record using its new indexes and counters. Its
finish reservation becomes the image allocation without a second charge, beside
live index vectors. Small-file EOF and the free tail are patched as well.

The bootstrap was renamed away before ROOT readback: output is self-contained.
ROOT reports no zombie or recovery, checks every `x = i + 0.5` and `y = i + 10`,
every basket position/length/range, branch/tree byte totals, and logical EOF
against physical file size. Full output reports
`entries=61 tree_bytes=2762 END=24094 SIZE=24094`; the accepted prefix reports
`entries=32 tree_bytes=1434 END=22766 SIZE=22766`.

The emitted basket and index evidence is actual Rust output. Metadata finishing
is **fixed-schema replay**, preserving byte positions and reference-map layout;
it is not a general class-buffer serializer, arbitrary schema generation, or
opaque object relocation. The 128-slot fixture bounds this demonstration's
serialized indexes. Dynamic in-memory indexes still grow and consume the budget.

## Accounting boundary and remaining work

The probe charges reservations and exact visible Vec capacities before
allocation, transfers reservations without double counting, and charges old/new
buffers together during growth. It includes retained Rc storage headers and
controller allocation; input/decoded units; counter/offset/output columns;
manifest; writer payload/header/index storage; result queues; and the finish
image. Job scratch is reserved modeled workspace, not a running codec allocation.

Fixed stack state/fixture definitions, allocator rounding/bookkeeping,
standard-library/runtime I/O state, harness paths/arguments, printing/diagnostic
strings, OS caches, and external ROOT/Python allocations are excluded. These
numbers are neither RSS nor a global allocator audit. No arbitrary custom-codec
memory bound follows; real codecs must supply charged workspace contracts.

There are no worker threads, compression, real ROOT-reading pipeline, selected
block decoding, variable-length ROOT writer, general metadata growth serializer,
class/reference/collection codecs, UserInfo, large-file transitions, publication
or durability implementation, or full sink-return API here. Reader error strings
are demonstration diagnostics, not the final contextual error interface. The
source schema fixture and ordinary output files are not metadata/payload spills.
Indexes remain in RAM; arbitrarily long files under fixed RAM are not promised.

The self-contained HTML offers free-play and guided state scenarios independent
of Rust. Both scripts passed syntax compilation, and its pure walkthroughs ran
in Node. Browser policy blocked local file rendering; visual and browser
interaction verification is unavailable. No test suite was introduced.

## Recommended follow-on

Keep the selected contracts and carry these proof boundaries into module design.
Next, resolve [Validate RNTuple schema and storage boundaries with a throwaway prototype](https://github.com/denehoffman/froot/issues/17).
That evidence and this review unblock
[Choose crate module boundaries and public extension seams](https://github.com/denehoffman/froot/issues/15).
General serialization/codec resource behavior must later pass the existing
[acceptance gates](acceptance-gates.md); the successful narrow case does not
substitute for corpus coverage or performance calibration.
