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

froot accepts container headers from ROOT 5.34.00 through 5.34.38 and
6.00.00 through 6.40.04, including wide file positions. Each directory, key,
basket, and class layout still needs a supported decoder. For example, the
reader handles `TTree` v19 and v20, `TBranch` v12 and v13, and `TBasket`
v2 and v3. The writer uses the current froot output layouts for skims
from every supported release.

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
