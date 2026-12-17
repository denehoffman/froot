# RNTuple native coordinate and valueless-state probe

Research date: 2026-10-12. Supports [Validate RNTuple schema and storage boundaries with a throwaway prototype](https://github.com/denehoffman/froot/issues/17).

The pinned primary baseline is ROOT `v6-40-04`, commit
`1211eda93010f26710eafd527d1e66921bffdf8e`. Source facts below were checked
against that source and the installed project-shell headers. Run evidence means
the accompanying throwaway C++ producer/oracle actually ran under ROOT 6.40.04.
This note does not establish a Rust RNTuple parser, page unpacker, compression
implementation, memory bound, or writer.

## Actual producer and readback

`docs/prototypes/rntuple-boundaries/native_probe.C` accepts one output directory.
It writes `PROTOTYPE-native.root` through `RNTupleWriter::Recreate` into an
ordinary ROOT container, finalizes it by destroying the writer, then independently
opens it with both `RNTupleReader` and `Internal::RPageSource`. Its export is
`native.tsv`. Generated binaries and exports stay in scratch space; the source
is intended for the separate prototype branch.

The producer creates nested `std::vector<std::vector<double>>`,
`std::optional<int>`, and `std::variant<int,double>`. It explicitly commits a
cluster group after four entries, adds a second variant field through the ROOT
model updater, commits another cluster after entry seven, then finishes at twelve.
The model-extension recipe and deferred variant behavior are supported by ROOT's
own pinned test. [Model-extension producer and expectations](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/test/ntuple_modelext.cxx#L470-L550).

The nested recipe includes empty outer collections, empty inner collections,
and nonempty children. Readback checks nested values, optional presence/values,
active variant cases/values, and the absence of active alternatives for the
deferred variant's earlier entries against the producer recipe. The actual result:

```text
NATIVE_OK ROOT=6.40.04 entries=12 clusters=3 elements=18 deferred_valueless=4
```

Example invocation from the repository root:

```sh
rtk proxy mkdir -p /tmp/froot-rntuple-native-probe
rtk proxy direnv exec . root -l -b -q \
  'docs/prototypes/rntuple-boundaries/native_probe.C("/tmp/froot-rntuple-native-probe")'
```

## Field and physical identities

**Source fact:** field descriptors carry IDs, actual parents, literal names,
source type names, and structure roles; column descriptors separately carry
physical/logical IDs, owning field, representation, and first-element metadata.
Collection navigation operates on these relationships. Punctuation in a display
path is not an additional structural relationship. [Descriptors](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/inc/ROOT/RNTupleDescriptor.hxx#L178-L192),
[column identities](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/inc/ROOT/RNTupleDescriptor.hxx#L259-L271).

**Run evidence:** this small profile has the following actual IDs. Physical
column IDs happen to equal the corresponding field IDs; the export records them
separately, and this coincidence is not a format assumption.

| Field ID | Parent ID | Literal name | Observed source shape |
| --- | --- | --- | --- |
| 0 | root | nested | collection |
| 1 | 0 | _0 | collection |
| 2 | 1 | _0 | double leaf |
| 3 | root | maybe | optional collection |
| 4 | 3 | _0 | int32 leaf |
| 5 | root | choice | variant |
| 6 | 5 | _0 | int32 alternative |
| 7 | 5 | _1 | double alternative |
| 8 | root | lateChoice | deferred variant |
| 9 | 8 | _0 | int32 alternative |
| 10 | 8 | _1 | double alternative |

The actual descriptor's root ID is `18446744073709551614` and its parent is the
invalid ID `18446744073709551615`. These sentinel values belong to this oracle's
descriptor representation, not a new shared logical row coordinate.

Compression is explicitly zero. Observed column types are `Index64`, `Int32`,
`Real64`, and `Switch`. This profile does not exercise split transforms or
compressed-page decoding.

## Coordinate and page boundaries

**Source fact:** collection index elements are cumulative ends within a cluster.
The previous end determines a collection start, with zero as the start for the
cluster's first element. Switch child indexes likewise pair with the current
cluster ID. Global event positions, collection-element positions, and child-value
positions must therefore remain distinct. [Collection and switch access](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/inc/ROOT/RColumn.hxx#L284-L323).

**Run evidence:** cluster IDs/ranges are `0:[0,4)`, `1:[4,7)`, and `2:[7,12)`.
ROOT's descriptor iterable returned them in order `1,2,0` in this run. Consumers
must use actual entry ranges when assembling an event batch. Column-range
first-element coordinates are also exported: for example, cluster 1 begins at
global event 4, nested-inner element 8, and double-child element 6. These are
different axes.

With initial/max unpacked page targets of 32/64 bytes, cluster 2's nested-inner
index column has pages `[0,8)` and `[8,11)`, while its variant Switch column has
pages `[0,4)` and `[4,5)`. A public event partition cannot substitute for page or
child-element boundaries. There are 34 page records, 33 column-range records,
48 unpacked index values, 24 switches, and 46 scalar values in the export.

The `choice` and `lateChoice` Switch pages share actual disk locators in clusters
1 and 2 because their switch arrays are identical. Treating every logical column
as a uniquely owned disk allocation would contradict this positive producer case.

## Real deferred tag zero

**Source fact:** ROOT reads tag zero as a state with no valid alternative and
sets its internal C++ variant tag accordingly; active tags select children with
cluster-local child indexes. ROOT's model-extension test explicitly checks that
earlier deferred entries hold neither alternative. [Variant read implementation](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/src/RFieldMeta.cxx#L1721-L1764),
[deferred read expectations](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/test/ntuple_modelext.cxx#L538-L546).

**Run evidence:** field 8's principal Switch first-element index is 4. Cluster 0
contains a synthesized page with locator type 128 (`kTypePageZero`), no disk
offset, and no page checksum. Low-level `RColumn` reads return tag/index `(0,0)`
for events 0–3; its alternative columns contain zero elements there. This is real
ROOT-produced deferred metadata, not fabricated zero bytes or a thrown C++
assignment. [Zero-page construction](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/src/RNTupleDescriptor.cxx#L259-L286),
[extended-column synthesis](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/src/RNTupleDescriptor.cxx#L938-L981).

In this installed libstdc++ profile, the ROOT-read `std::variant<int,double>` has
`index()==255`, neither `holds_alternative` check succeeds, and
`valueless_by_exception()==false` for those four entries. The export preserves
that observation in `CPPVARIANT`; it does not use this convenience method to
replace the source Switch tag. **Inference:** a Rust adapter should interpret
source tag zero directly instead of inferring source state from C++ object-default
or convenience-method behavior.

## Export contract and evidence boundary

The tab-separated, newline-delimited export begins with
`FORMAT froot-native-boundary-v1` and `ROOT 6.40.04`. Numeric role values are
ROOT's enum (`1` leaf, `2` collection, `3` record/root, `4` variant in this profile).
Empty root name/type cells are preserved. Literal metadata strings in this fixed
profile contain no tabs/newlines; this is not a general escaping format.

| Record | Columns following the record tag |
| --- | --- |
| FIELD | field ID, parent ID, literal name, source type, numeric role |
| COLUMN | physical ID, owning field ID, type name, representation, first element |
| CLUSTER | ID, first global event, event count |
| RANGE | physical column ID, cluster ID, first global element, element count, suppressed |
| PAGE | physical column ID, cluster ID, first local element, element count, locator type, position or `-`, stored bytes, checksum-present |
| INDEX | field ID, cluster ID, local element index, cumulative child end |
| SWITCH | field ID, cluster ID, local event index, source tag, local alternative-child index |
| SCALAR | field ID, cluster ID, local child index, scalar value |
| EVENT | global event, cluster ID, local event |
| OUTER | global event, outer ordinal, inner element count |
| ELEMENT | global event, outer ordinal, inner ordinal, value |
| OPTIONAL | global event, present flag, value or `-` |
| VARIANT | top-level literal field name, global event, source tag, child index, case ordinal or `-`, value or `-` |
| CPPVARIANT | top-level literal field name, global event, C++ index, C++ valueless flag |

`INDEX`, `SWITCH`, and `SCALAR` are actual ROOT-unpacked column reads, rather than
arrays inferred from expected event values. `EVENT` through `CPPVARIANT` form a
separate high-level readback oracle. `VARIANT` combines the raw source Switch
with a high-level value only when an alternative is active. Absent outer
collections still have `EVENT` records; empty inner collections have `OUTER`
records and no `ELEMENT` records. Consumers must not erase either distinction.

**Limitation:** exporting an unpacked column bypasses the implementation work of
container discovery, envelope/integrity parsing, page retrieval/unpacking, and
compression. It permits a Rust schema/coordinate adapter experiment, not a claim
that Rust can independently read this ROOT file. ROOT's own allocations and
scheduling are outside the Rust prototype's memory accounting.
