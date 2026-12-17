# Sparse objectwise TClonesArray qualification

Ticket [#31](https://github.com/denehoffman/froot/issues/31) extends the shared
Sequence/Record storage with Optional validity. ROOT 6.40.04 generates and
independently reopens `sparse.root`; the library interprets all runtime bytes
in Rust. The manifest records provenance, hash, class versions, keys, baskets,
expected extents/occupied positions and traceable malformed mutations.

Both TLorentzVector 4 and TVector3 3 use TClonesArray 4 and TObject 1, with
bypass disabled. Standalone keys cover sparse/trailing, leading, all-hole,
empty and dense collections. An unsplit TBranchObject tree persists nine
events in three baskets per field:

| Event | Serialized extent | Occupied slot indices |
| --- | --- | --- |
| 0 | 0 | none |
| 1 | 3 | 0, 1, 2 |
| 2 | 4 | 0, 2 |
| 3 | 8 | 0, 2 |
| 4 | 4 | 1, 3 |
| 5 | 5 | none |
| 6 | 2 | 0, 1 |
| 7 | 6 | 0 |
| 8 | 0 | none |

`SetLast` explicitly declares trailing empty slots, including a nonempty extent
with no objects. Initial allocation capacity is 100 and is not logical data.
A fixture-only subclass sets lower bound -3 after ordinary insertion. ROOT
readback confirms lower bounds, byte names, IDs, status bits, all coordinates,
source versions, slot absence and complete extent. Event readback explicitly
enables auto-delete to obtain fresh arrays: ROOT reuse without clearing can
retain preceding dense values at absent slots, and clearing a reused array
with this fixture's artificial negative bound is not a qualified oracle.
No reused-state observation defines stored content.

```sh
direnv exec . python3 tests/fixtures/clones_sparse/generate.py
direnv exec . python3 tests/fixtures/clones_sparse/generate.py --verify
python3 tests/fixtures/clones_sparse/generate.py --check
```

Rust tests observe public owners, schemas, retained batches/row/bulk views,
external decoder construction and writer-input preflight, sources and budgets.
They compare multiple batch partitions, masked native columns and row presence;
verify retained views after owner destruction; reject foreign handles; exercise
resource refusal/release/retry; and reject missing/duplicate slot dispositions
or missing present children. Optional bulk storage cannot become a nonoptional
physics writer input implicitly. Invalid presence, a hole claiming nonexistent
payload, persistent reference bits, and a bad later event prove failed output
is not published, earlier batches survive, and known event/slot context remains.

Presence bytes denote Optional values, not object-reference tags. Holes consume
no object payload and do not create reference targets. Supported physics records
are streamed independently; persistent TRef and pointer/alias/cycle graphs,
memberwise/split transport, nested variable element growth, arbitrary classes,
historical versions, compression and collection output are not qualified here.
