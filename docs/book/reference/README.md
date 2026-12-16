# Specialist reference

The [user guide](../guide/README.md) covers ordinary file reads and writes.
Run `cargo doc --no-deps --open` in the checkout for type signatures and
public methods.

| Topic | Details |
| --- | --- |
| [Read plans and batch limits](read-plans.md) | Entry ranges, nested selections, basket reuse and memory limits. |
| [Writer options and layouts](writer-options.md) | Skim support, custom destinations, compression, publication and durability. |
| [Typed mappings and writer inputs](mappings.md) | Borrowed application views, schema binding, conversions, and passing columns to a writer. |
| [Named objects, class codecs, and TTree metadata](objects.md) | StreamerInfo, version and checksum dispatch, custom decoders and encoders, TTree UserInfo, physics objects, and TClonesArray. |
| [RNTuple layouts and attributes](rntuple.md) | Native and streamed fields, projections and aliases, deferred fields, and linked attribute sets. |
| [Sources, memory, and I/O guarantees](resources.md) | ByteSource adapters, accounted memory and retry, compression, finalization, cancellation, and parallel execution. |

## Compatibility and evidence

Read and write support depend on the stored class version and physical
layout. Discovery can report a key even when its payload has no supported
decoder. A supported projection can skip unrelated fields when it can
interpret all of its required storage. Writers produce the selected target
schema and encoding.

froot accepts container headers for 4.00.00 (including Geant4 files),
5.23.02 through 5.34.38 and 6.00.00 through 6.40.04. Each key, basket and
class layout still needs a supported decoder. The reader recognizes `TTree`
v16–20, `TBranch` v8–13 and `TBasket` v2–3. It can discover older `TTree`
v5 layouts, including branches whose baskets reside in the tree metadata.
Those resident baskets are unavailable for iteration.

Use `file.tree(name)` for `TNtuple` v2 and `TNtupleD` v1 as well as `TTree`.
`tree.index()?` loads an optional `TTreeIndex` on demand. Iteration stays
in entry order. Positional reads leave aliases and friend trees unevaluated.
Passing `source.schema()` to `create_tree` keeps the source class. A `TNtuple`
uses `f32` branches and a `TNtupleD` uses `f64` branches. Skims write the
current `TTree` layout without recreating aliases, friend links or indexes.
The default `Float16_t` and `Double32_t` leaf encodings read
as `f32` and `f64`. Range-qualified encodings need a separate decoder.
Skims of these leaves and `TLeafG` use ordinary primitive output types.

- The [class inventory](../../research/root-models.md) compares the explicit
  ROOT models in uproot, UnROOT.jl and groot with froot's coverage.

- [Historical ROOT fixtures](../../../tests/fixtures/ttree_legacy/README.md)
  show which releases produced the test files and how to check the skims.
- [Release qualification](../../research/release-qualification.md) records
  the checked read and write corpus, ROOT readback, and Linux feature
  builds.
- [TTree compatibility](../../design/milestone-one-compatibility.md) and
  [RNTuple compatibility](../../design/rntuple-milestone.md) define the
  intended scope and extensions that remain deferred.
- [Developer notes](../../development.md#fixture-and-format-evidence) link
  to pinned fixture manifests and wire-format evidence.
