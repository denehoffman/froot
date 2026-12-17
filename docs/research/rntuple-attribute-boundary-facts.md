# RNTuple attribute boundary: pinned ROOT observation

Research date: 2026-10-12. Scope: the attribute portion of
[Validate RNTuple schema and storage boundaries with a throwaway prototype](https://github.com/denehoffman/froot/issues/17).
The source pin is ROOT `v6-40-04`, commit
`1211eda93010f26710eafd527d1e66921bffdf8e`; the project-shell producer and reader
both reported **6.40.04**. This note establishes an exact-version ROOT oracle,
not a Rust attribute wire encoder or bounded-memory proof.

## Observed producer and readback

The throwaway helper `docs/prototypes/rntuple-boundaries/attribute_probe.C`
creates an ordinary `TFile`, uses `RNTupleWriter::Append` for an owner dataset
named `events`, and creates native sets `calibration` and `monitor`. Each set has
`code: std::int32_t` and `label: std::string`. It explicitly commits every range,
destroys the writer, closes the file, and reopens the finalized owner and linked
sets. It also rejects a zombie or recovered ROOT file.

Run it in an existing private scratch directory:

```sh
rtk proxy direnv exec . root -l -b -q 'docs/prototypes/rntuple-boundaries/attribute_probe.C("/tmp/froot-rntuple-attribute-PROTOTYPE")'
```

The verified invocation exited zero and printed
`ATTRIBUTE_PROBE_OK ROOT=6.40.04 owner_entries=12 sets=2 attr_rows=8`.
ROOT emitted its expected experimental-attributes warning and empty-query-range
warnings. Generated files are `PROTOTYPE-attributes.root` and `attributes.tsv`
inside that directory; neither is production output.

The owner has 12 entries. Direct `LoadEntry(original_rowid)` readback produced
these calibration rows, in persisted commit order:

| Original row ID | Start | Length | Code | Label |
| --- | --- | --- | --- | --- |
| 0 | 0 | 0 | 10 | empty_zero |
| 1 | 3 | 3 | 11 | inner |
| 2 | 0 | 6 | 12 | wide |
| 3 | 3 | 3 | 13 | same_start |
| 4 | 6 | 6 | 14 | tail |
| 5 | 12 | 0 | 15 | empty_eof |

Monitor rows are `(id=0,start=0,length=0,code=100,label=monitor_empty)` and
`(id=1,start=0,length=12,code=101,label=monitor_all)`.

**Observation:** ROOT's catch-all `GetAttributes()` returns calibration IDs
`0,2,1,3,4,5`, including both empty rows, while direct persisted enumeration is
`0,1,2,3,4,5`. Equal-start rows retain their relative commit order. A coverage
query for entry 3 returns `2,1,3`; entry 6 returns `4`; entry 12 returns nothing.
The two empty stored rows cover no entries and are not global defaults.

Containing `[3,6)` returns `2,1,3`; contained inside `[3,6)` returns `1,3`.
Contained inside `[0,12)` returns `2,1,3,4`, omitting empty rows. Empty query
ranges `[0,0)` and `[12,12)` return no rows for either range-query method.
These are full containment predicates, not arbitrary overlap predicates.
The pinned reader collects `(range,original index)` pairs and stable-sorts by
start, while filtered iteration skips empty stored rows.
[Construction and sorting](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/src/RNTupleAttrReading.cxx#L20-L70),
[empty-query behavior](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/src/RNTupleAttrReading.cxx#L116-L157),
[containment and empty-row filtering](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/src/RNTupleAttrReading.cxx#L161-L209).

The actual set descriptors report schema **1.0**. Both actual stored schemas
contain `_rangeStart: std::uint64_t`, `_rangeLen: std::uint64_t`, and untyped
record `_userData`, in that order. `code` and `label` are children of `_userData`.
The exported root parent descriptor ID is `18446744073709551614`; it is a ROOT
descriptor identity, not an inferred name hierarchy.
[Schema constants and wrapper](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/inc/ROOT/RNTupleAttrUtils.hxx#L21-L54),
[normative schema](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/doc/BinaryFormatSpecification.md#L858-L876).

**Observation:** ordinary directory-key enumeration exposes only `events`,
class `ROOT::RNTuple`; `TFile::Get("calibration")` and `Get("monitor")` return
null. Set discovery comes from the owner's attribute descriptors, then
`OpenAttributeSet(name)`. The linked anchors are hidden, rather than independent
ordinary metadata objects in the directory listing.
[Hidden publication implementation](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/src/RMiniFile.cxx#L1347-L1385).

## Export contract

`attributes.tsv` is ASCII tab-separated, with literal names and values that
contain no tabs or newlines. IDs in query results are original persisted row
IDs, comma separated; `-` denotes no results.

| Record | Subsequent fields |
| --- | --- |
| `OWNER` | owner entry count |
| `SET` | set name, schema major, schema minor |
| `FIELD` | set name, field ID, parent ID, field name, type name (empty for `_userData`) |
| `ATTR` | set name, original row ID, start, length, code, label |
| `ALL` | set name, ROOT catch-all IDs in its stable start order |
| `QUERY` | set name, `cover`/`contains`/`inside`, query start, query length, ROOT result IDs |
| `KEY` | ordinary key name, class name |

For `cover`, start is the queried entry index and exported length is zero as a
record-format sentinel; ROOT is called with an entry index, not an empty range.
For `contains` and `inside`, start and length describe the actual half-open query
range. The macro exports 38 ROOT query results across both sets. Comparing
membership separately from ordering permits a Rust prototype to preserve
original source order without misrepresenting ROOT's sorted convenience API.

## Source-backed limits and remaining boundaries

The actual ROOT producer captures the current owner entry count in
`BeginRange`, then subtracts it from the current count in `CommitRange`.
Overlaps here come from concurrently pending handles, not an arbitrary
retrospective start/end API. A Rust API accepting explicit ranges inside already
accepted owner entries is a separate chosen design; this producer does not
prove its admission, overflow, or pre-mutation checks.
[Producer range methods](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/src/RNTupleAttrWriting.cxx#L108-L142).

The pinned specification prohibits nested attribute sets, projected/alias
columns, and streamer-role fields within attribute sets. The writing
implementation explicitly rejects projected fields and streamer fields. Names
must be nonempty and distinct; `__` prefixes are reserved. These restrictions
are primary-source facts, not additional empirical rejection fixtures in this
probe.
[Specification restrictions](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/doc/BinaryFormatSpecification.md#L837-L855),
[producer validation](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/src/RNTupleAttrWriting.cxx#L17-L29),
[name checks](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/src/RNTupleWriter.cxx#L179-L202).

ROOT 6.40.04 reads all attribute ranges into its own heap vector before sorting.
Its oracle allocations are outside the Rust prototype's budget. The TSV crosses
a decoded interchange boundary: consuming it demonstrates shared logical
representation and range semantics, not footer-link parsing, attribute page
decoding, wire writing, general nested-native schema compatibility, arbitrary
minor-schema extension handling, or a whole-process memory ceiling. The helper
does not select froot policy or modify production code, dependencies, tests,
Git branches, commits, pushes, or GitHub issues.
