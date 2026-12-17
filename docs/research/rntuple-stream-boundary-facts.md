# RNTuple streamed-value boundary probe

Research date: 2026-10-12. Supports [Validate RNTuple schema and storage boundaries with a throwaway prototype](https://github.com/denehoffman/froot/issues/17). Primary baseline: ROOT `v6-40-04`, commit `1211eda93010f26710eafd527d1e66921bffdf8e`; project-shell runtime **6.40.04**. Source facts and local observations are distinguished below. This producer/oracle is a throwaway artifact, not a Rust RNTuple engine or a compatibility gate.

## Source-owned boundary

`RStreamerField::AppendImpl` constructs a new recording `TBufferFile` for each value and calls its known class's `Streamer` directly. It appends that buffer's bytes to its byte column and appends a cumulative cluster-local end to its index column. Reading selects the interval through the index, reads exactly that byte interval, and calls the known class's streamer in a new buffer. The field resets its cumulative index when committing a cluster. This class body is distinct from an outer `WriteObjectAny` object/class-tag envelope. [Implementation and representations](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/src/RFieldMeta.cxx#L1310-L1418), [cluster reset declaration](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/inc/ROOT/RField.hxx#L237-L281).

The recording buffer collects encountered streamer information. Serialized extra type information contains a ROOT-streamed `TList`; registration occurs before connecting streamer fields. This is evidence for sharing classic class-body codecs and metadata facilities behind a format-specific interval adapter. It is not evidence that native RNTuple column encodings can be decoded by a classic object streamer. [Recording and registration](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/src/RFieldMeta.cxx#L1310-L1458), [TList serializer/deserializer](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/src/RNTupleSerialize.cxx#L2260-L2296).

`RColumn::GetCollectionInfo` produces a cluster-local start and count from stored cumulative ends. `ReadV` copies actual unpacked stored elements, advancing through pages when necessary. The probe uses those APIs on independent index and byte columns connected to the dataset's actual `RPageSource`; it never obtains its exported bytes by reserializing objects recovered by a high-level reader. The exported file is an unpacked byte-column extraction, not a byte-for-byte copy of the whole ROOT container or its sealed/checksummed pages. [Column read and collection-coordinate APIs](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/inc/ROOT/RColumn.hxx#L166-L351), [source unseal/unpack path](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/ntuple/src/RPageStorage.cxx#L583-L606).

For `TClonesArray`, disabling `BypassStreamer` selects the per-object streamer route. Its objectwise writer emits presence markers for each logical slot; its reader retains the serialized logical extent and reconstructs holes. Its custom outer streamer does not necessarily call the recording callback for its own class's `StreamerInfo`. Source class identity/version/checksum in the field descriptor therefore remains independently relevant. [Bypass choice](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/core/cont/src/TClonesArray.cxx#L295-L325), [objectwise read/write](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/core/cont/src/TClonesArray.cxx#L744-L909).

## Actual producer and consumer observation

Runnable macro: `docs/prototypes/rntuple-boundaries/stream_probe.C`, retained with the separate prototype capture. Invoke inside the pinned development shell, with an existing scratch output directory:

```sh
rtk proxy direnv exec . root -l -b -q 'docs/prototypes/rntuple-boundaries/stream_probe.C("/tmp/froot-rntuple-stream-PROTOTYPE")'
```

The macro writes an ordinary ROOT container named `PROTOTYPE-stream.root`, dataset `streamed`, four explicit `RStreamerField` fields, four rows, and two explicitly committed clusters. Compression is zero; initial and maximum page targets are 64 and 128 bytes. Both clone arrays call `BypassStreamer(false)`. Repeated values are intentionally unchanged, so independent serialized contexts can be compared across rows and clusters. The macro verifies both the exported exact class-body intervals in fresh read buffers and the finalized dataset through the ordinary `RNTupleReader`.

Observed successful output:

```text
STREAM_BOUNDARY_OK ROOT=6.40.04 fields=4 entries=4 stored_intervals=16 bytes=1920
```

| Field | Stored descriptor class/version | Descriptor checksum | Index/byte encoding | Bytes per value | Verified content |
| --- | --- | --- | --- | --- | --- |
| `p4` | `TLorentzVector` / 4 | 3823026593 | `Index64` / `Byte` | 64 | `(1.25, -2.5, 3.75, 10)` |
| `v3` | `TVector3` / 3 | 2880880158 | `Index64` / `Byte` | 40 | `(5.25, -6.5, 7.75)` |
| `dense` | `TClonesArray` / 4 | 3066088035 | `Index64` / `Byte` | 187 | Extent 2; present slots 0 and 1; `TLorentzVector` elements |
| `sparse` | `TClonesArray` / 4 | 3066088035 | `Index64` / `Byte` | 189 | Extent 4; present slots 0 and 3; interior slots 1 and 2 absent |

For every field, the first interval in cluster 1 starts at local byte coordinate zero, independent of the concatenated export file's offset. All four payloads of each individual field are byte-identical across contexts and clusters. Each exact interval was consumed fully by a new class-body `TBufferFile`; no class/object reference map was carried over from a prior value. `RColumn::MapV` additionally records the actual page fragments covering each value, and every clone interval crosses at least two stored pages. This corroborates the adapter's need to distinguish a value interval from a physical page.

The actual descriptor extra information is one dataset-wide content record (`contentId=1`, empty type name, type version 0) of **970 bytes**, exported unchanged as `PROTOTYPE-stream-info-0.bin`. Its actual serialized `TList` contains encountered `TLorentzVector` v4 and nested `TVector3` v3 streamer information with the checksums above. It contains no `TClonesArray` streamer-info record in this profile. The clone field descriptor and its body nevertheless both identify version 4, and ROOT reads it successfully. The finding supports retaining declared field metadata and encountered nested metadata separately; it does not imply that all custom streamers emit a metadata record for themselves.

Observed raw class-body framing: `p4` begins with a big-endian byte count and version 4, a 10-byte `TObject` base body, a complete 40-byte `TVector3` v3 body, and an 8-byte big-endian energy. `v3` begins with a byte count and version 3, a 10-byte `TObject` base body, then three 8-byte big-endian components. This narrow framing can be checked by a Rust bounded class-body codec independently of ROOT's native column unpacking. It establishes only these current producer class versions, not historical or arbitrary custom streamers. [Current TLorentzVector streamer](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/math/physics/src/TLorentzVector.cxx#L298-L319), [current TVector3 streamer](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/math/physics/src/TVector3.cxx#L418-L437).

## Export contract and limits

`stream-payloads.bin` concatenates actual unpacked byte-column intervals in field-major order, without extra framing. `stream.tsv` uses tab-separated tagged lines:

- `ORIGIN`, producer, version, extraction method.
- `EXTRA`, exported filename, content ID, type name, type version, content bytes.
- `INFO`, encountered class name, class version, checksum.
- `FIELD`, field name, descriptor type name, descriptor type version, descriptor checksum, index encoding, byte encoding.
- `SOURCEFIELD`, source field ID, parent field ID, name, class, role (`streamer`).
- `COLUMN`, physical column ID, owning source field ID, column index within that field, encoding.
- `CLUSTER`, cluster ID, first global event, number of events.
- `INTERVAL`, field name, event, cluster ID, local start, local end, export offset, length, fresh context ID.
- `BODY`, field name, event, body class version, framing kind.
- `PAGE_PART`, field name, event, cluster ID, local start, local end of a fragment within one actual mapped byte-column page; fragments partition that value interval.
- `VALUE`, field name, event, x, y, z, and optional energy.
- `CLONES`, field name, event, extent, comma-separated present slot indices, body version, `objectwise`.

The interval manifest includes descriptor identity separately from actual body framing. It is an oracle input for a throwaway Rust adapter, not a supported public format or a replacement for Rust envelope/page/index parsing. ROOT performs the source's unpacking, page checksum handling, metadata registration, and C++ clone decoding. ROOT allocations and this export process are outside any Rust prototype capacity budget. The fixture does not cover memberwise clones, split classic trees, trailing empty clone slots, old class versions, arbitrary pointer graphs, compressed index representatives, native field projection, full RNTuple writer metadata, or adversarial malformed class bodies. No tests, production dependencies, commits, pushes, or issue changes were made by this research task.
