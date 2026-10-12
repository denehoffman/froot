# THROWAWAY TTree pipeline feasibility probe

Question: can the agreed no-spill pipeline preserve charged storage lifetimes,
ordered progress, recoverable reader pressure, and finish admission in a narrow
representative case? This folder is primary-source design evidence, not froot's
implementation or a production library interface.

## Run

From the repository root, use the existing pinned development shell:

```sh
rtk proxy direnv exec . bash docs/prototypes/ttree-pipeline-feasibility/run.sh
```

Requires the project's Rust toolchain, Python 3, RTK, and ROOT **6.40.04**.
No dependencies are added. The runner uses a new private
`/tmp/froot-pipeline-PROTOTYPE.*` directory and removes it on exit. To inspect
the generated files and reports, set `FROOT_PROTOTYPE_KEEP=1` for that command.
The sources, rather than machine-specific ROOT binaries, are the captured assets.

Open [logic.html](logic.html) directly to use the independent free-play diagram
and guided reader, scheduler, writer, and cancellation walkthroughs. Its amounts
are illustrative; it does not execute Rust or serialize ROOT files. Browser
policy blocked local file rendering in this agent environment; script syntax
and pure model execution were checked separately. Visual/browser interaction
verification is unavailable.

## What actually runs

- `account.rs`: RAII reservations and exact visible Vec capacities. Growth
  reserves the full replacement while the old allocation remains live.
- `model.rs`: synthetic big-endian input and offset tables with unequal
  counter/x/value basket boundaries. It decodes complete simulated units in
  dependency order into compact native columns, shrinks attempted intervals,
  publishes only on success, and preserves the unpublished entry on pressure.
  Shared batches survive reader destruction and release only with their last
  owner. A separate byte view compares pinning 256 bytes with copying 8 bytes.
- `model.rs` also provides deterministic job completion and cancellation.
  Scratch is a reservation; completed result storage is actually allocated and
  charged. Later completion waits for the protected earliest job. No threads,
  operating-system scheduler, compression, or asynchronous I/O run here.
- `wire.rs`: Rust emits fresh, uncompressed primitive baskets for `x/D` and
  `y/I` with respective targets of four and five rows. Pending capacity grows
  on demand. Index capacities remain in RAM, including Rust struct padding.
  A known growth refusal occurs before event/output mutation. An admitted
  partial final basket already owns its needed index slot.
- `froot_finish_profile.C` and `froot_finish_annotate.py`: ROOT produces a
  fixed schema/bootstrap, including class maps, StreamerInfo, directory keys,
  and 128 serialized slots per branch. Distinct full-array wire sentinels locate
  patch sites; reflection offsets never become Rust wire offsets.
- Rust copies that bootstrap with a charged 512-byte buffer, appends its own
  baskets, and finishes by patching an unchanged-size tree image and file/free
  tail fields. The finish image's reservation is charged from open onward and
  becomes its allocation without double counting. This is **schema-specific
  replay**, not a general metadata serializer or arbitrary opaque relocation.
- `froot_finish_readback.C`: independent ROOT opens both successful files after
  the input bootstrap was renamed away. It checks every primitive value, basket
  position/length/entry range, tree/branch totals, absence of recovery, and
  logical EOF equal to file size. Failed output is intentionally incomplete.

`froot_finish_basket_oracle.C` and `froot_finish_layout_check.py` preserve the
earlier C++ framing oracle and Python layout experiment. Neither is substituted
for the integrated Rust run. The sample `.offsets` file belongs to the default
`/tmp` bootstrap; the runner regenerates its matching manifest every time.

## Accounting boundary and limitations

Measured live/peak means **charged reservations plus tracked capacities**, not
process RSS or all allocator activity. The controller's Rc allocation and the
heap storage for retained batch/byte-view headers are included. Input/decoded
buffers, counters/offsets/columns, manifest bytes, pending writer buffers, basket
headers, index vectors, queued result vectors, and the finish image are included.
Reservations that stand for modeled codec scratch are also included.

Fixed control arrays, fixture definitions, and execution state live on the
stack. Allocator rounding/bookkeeping, standard-library/runtime I/O state,
paths/arguments supplied by the harness, diagnostic error strings and printing,
OS caches, and external ROOT/Python processes are excluded. There is no global
allocator audit or bound for arbitrary third-party codec allocations. A real
codec must declare and charge its retained/transient workspace separately.

Reader transport, decoding framing, and scheduler concurrency are modeled.
The reader does not parse the generated ROOT file. Writer evidence is limited
to this fixed small-file, raw-primitive profile and preallocated metadata shape;
there is no arbitrary metadata growth serializer, compression, variable-length
ROOT writer, class codec, collection/reference graph, UserInfo, path publication,
durability, general sink-return interface, or large-file transition. No metadata
or payload is spilled to disk: scratch files are the input schema fixture and
ordinary new-file outputs. Index/metadata growth limits file length under RAM
budgets; no constant-memory arbitrary-length claim follows.

The demonstration budgets are scenario parameters, not proposed defaults,
performance calibration, release thresholds, or universal minimum requirements.
No production files, Cargo dependencies, or test suites are changed.
