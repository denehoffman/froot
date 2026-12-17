# Physics writer qualification

Ticket [#29](https://github.com/denehoffman/froot/issues/29) adds independent
encoder plans for TLorentzVector 4, TVector3 3 and their TObject 1 bases. ROOT
6.40.04 is only the external producer/readback oracle; runtime emission is Rust.

`metadata.py` exports class declarations from the committed
`physics_events/events.root` producer fixture, through the existing metadata
exporter. The extra table contains TLorentzVector, TVector3, TBranchObject and
TLeafObject declarations. TObject and the common container/tree classes use the
original qualified table. Names, versions, checksums and member declarations
are inputs to Rust metadata encoding, with no serialized object templates,
file offsets or producer payloads in production code. The manifest records
source/declaration hashes and pinned ROOT provenance.

`verify.py` creates eight fresh files with `examples/write_physics.rs`: standalone
TLorentzVector and TVector3, plus empty, 19-entry buffered and 19-entry explicitly
flushed trees for each class. The input objects/columns come from the committed
standalone and event fixtures; their existing generators, manifests and
independent ROOT readback remain canonical. Five-row appends, seven-row baskets
and explicit flush profiles exercise different boundaries and final partial
baskets. Output is raw, small-file positions, TBranchObject 1, TLeafObject 4,
TBasket 3 with large-key 1004 positions, cycle 1, deterministic timestamps and
nil file UUID.

The independent C++ verifier checks final EOF/free-tail bookkeeping without
recovery, exact class versions/checksums, one declared key/branch, every entry's
four-vector or three-vector components and base ID, nested/base reference state,
and standalone signed zero. Output hashes, layouts, software environment and
trial configurations are retained in `output-manifest.json`. The existing i32
output readback must continue to match its approved hashes.

```sh
direnv exec . python3 tests/fixtures/physics_write/metadata.py
direnv exec . python3 tests/fixtures/physics_write/verify.py
direnv exec . python3 tests/fixtures/physics_write/metadata.py --verify
direnv exec . python3 tests/fixtures/physics_write/verify.py --verify
python3 tests/fixtures/physics_write/metadata.py --check
python3 tests/fixtures/physics_write/verify.py --check
```

Routine Rust tests and hash checks require no ROOT. Tests observe public
writer/registry/codec, shared record, budget and seekable-destination seams:
explicit targets, frozen non-Send external plans, required child conflicts,
input incompatibility, preflight refusal/retry, charged workspace refusal,
partial codec and sink errors, terminal Failed state, and final-flush failure
after complete emission. They do not inspect private serializers or buffers.

The class declaration inventory is fixed to the qualified standard classes in
this slice. New custom class declarations, split/memberwise output, reference
graphs, compression, multiple datasets/objects and filesystem publication are
subsequent work. A custom encoder must implement the declared wire contract;
its own returned success is not independent evidence of ROOT compatibility.
