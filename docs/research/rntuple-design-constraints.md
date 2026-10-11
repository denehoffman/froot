# RNTuple constraints for a shared froot I/O design

Research date: 2026-10-11. Question: [Document RNTuple format constraints for a shared I/O design](https://github.com/denehoffman/froot/issues/3).

This note distinguishes specified storage behavior, behavior of ROOT's pinned implementation, and architectural inferences. It does not select Rust traits, a release policy, or a batch representation. No fixtures, implementation, or benchmarks were produced.

## Evidence baseline and a consequential version difference

The current ROOT 6.40 binary specification identifies itself as **1.0.2.1**. Its compatibility rules distinguish epoch changes from optional extensions and incompatible features. Readers must reject unknown feature flags, skip an unsupported field together with its enclosing top-level field and dependent projections, and use declared frame lengths to skip extensions while still checksumming them. Header and footer flags must both be considered. Bit 0 identifies nested deferred columns introduced by merging differently encoded collection columns. These are binary compatibility rules, not a guarantee of arbitrary C++ schema evolution. [ROOT 6.40 binary specification, Versioning Notes, Feature Flags, and Compatibility](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

The exact **v6-40-04 source tag** reports **1.0.2.0** in its anchor constants. [Tagged RNTuple.hxx, lines 79–82](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/inc/ROOT/RNTuple.hxx#L79).

That tag's `CheckFeatureFlags` rejects every nonzero flag; both header and footer deserialization call it. The serializer also carries schema extensions in the footer, including fields and alternative column representations, and serializes streamer information as a ROOT-streamed TList. [Tagged RNTupleSerialize.cxx, schema description, footer, flag checking, and streamer-info serialization](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/src/RNTupleSerialize.cxx#L1351).

**Inference:** the installed ROOT 6.40.04 is a useful interoperability oracle, but cannot demonstrate every feature in the current branch specification. A compatibility matrix needs the format epoch, used features, supported field mappings, and producer release/patch. A broad “ROOT 6.40 compatible” label would hide this difference. Epoch-0 prototype files require an explicit historical-support decision.

## Schema has logical fields and separate physical columns

The specified native model includes records, variable and fixed-length collections, variants, and nullable values; native class fields disallow runtime polymorphism and virtual inheritance. [Binary specification, Type Mapping](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

ROOT's field interface maps a serializable type or subfield container to primitive columns. Record fields have no principal column of their own; variable collections use a principal offset column. Field version identifies changes in the type-to-column mapping, while type version identifies changes in the C++ type. Type aliases, checksums, repetition counts, and parent relationships have separate roles. Readable column representations can exceed writable ones—for example widening an integer during reading. ROOT explicitly describes its own field hierarchy as unsuitable for user subclass extension. [Tagged RFieldBase.hxx](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/inc/ROOT/RFieldBase.hxx#L73).

The descriptor separately records field identity, logical versus physical column identity, representation index, stored bit width, deferred starting element, optional value range, and whether a column aliases another. Cluster column ranges hold element counts and compression settings; suppressed representations have no pages. The descriptor can synthesize zero pages for deferred columns. [Tagged RNTupleDescriptor.hxx, field/column descriptors and page ranges](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/inc/ROOT/RNTupleDescriptor.hxx#L209).

**Inference:** a shared logical schema should not equate a field, a physical column, a Rust type, or a streamer. Rust extensibility can improve on ROOT's extension policy without copying its inheritance hierarchy. Preserve source type identity and version metadata even if callers use Rust records; otherwise typed conversion and faithful writing become difficult to distinguish. A field's physical encoding can vary with the cluster, so a global decoder choice made once from its logical type is insufficient.

## Collections require a distinct element coordinate system

In the tagged implementation, vector/RVec writing appends flattened child values and cumulative end offsets. The cumulative count resets at cluster commit. Reading obtains collection start and length from the offset column before reading the child's range. Simple child values use vector reads; complex children use their own field readers. Bulk RVec reading walks offset pages and allocates an auxiliary item-value buffer. [Tagged RFieldSequenceContainer.cxx, RRVecField and RVectorField](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/src/RFieldSequenceContainer.cxx#L518), [cluster reset in its header](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/inc/ROOT/RField/RFieldSequenceContainer.hxx#L252).

Nullable fields use an index column pointing to the non-null items; their subclasses handle the in-memory differences between optional values and unique pointers. [Tagged RFieldSTLMisc.hxx, RNullableField](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/inc/ROOT/RField/RFieldSTLMisc.hxx#L190).

**Inference:** event index, cluster-local index, child-element index, and byte offset are different coordinates. Nested collections compose these mappings. A Rust batch may expose normalized offsets, chunks, or borrowed views, but that is an API decision. An event-count batch limit alone cannot bound memory: one event can contain a very large collection. The design must decide how it handles an oversized event, and account for offset pages and child-value buffers as well as visible batch values. Nullable collection encoding does not establish a general object-identity or reference-graph facility.

## Pages enable projection; they do not prescribe an application batch

ROOT's page source maintains the active physical columns selected by model fields/views. It offers page loads by global or cluster-local element index, sealed-page reads, and cluster loads for a supplied column set. A source may fetch extra columns; asynchronous cluster preloading, page caching, pinning, and parallel unpacking are implementation policies. [Tagged RPageStorage.hxx, RPageSource](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/inc/ROOT/RPageStorage.hxx#L710).

The ROOT file source reads/decompresses header and footer separately and loads page-list metadata for each cluster group during attachment. Its later payload reads use scheduled/vector read requests. Dataset finalization writes a compressed footer before committing the file anchor. [Tagged RPageStorageFile.cxx, AttachImpl and CommitDatasetImpl](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/src/RPageStorageFile.cxx#L428).

ROOT's reader can infer a model or accept a compatible subset model, read individual subfields, and offer direct access only for mappable fields. Its active-entry tokens pin cache data. [ROOT 6.40 RNTupleReader reference](https://root.cern.ch/doc/v640/classROOT_1_1RNTupleReader.html).

**Inference:** projected event batches are compatible with RNTuple, but a projection requires its structural columns: requesting a vector member also needs the collection offsets. This is different from a stored projected-field alias. A range-oriented storage seam can support local reads now and remote range requests later. It should expose enough information to coalesce requests without requiring whole-file or whole-cluster materialization. Application batches need not align with storage pages or clusters. Bounded-memory claims must include schema/page-list metadata, compressed pages, unpacked pages, caches, and retained borrowed batches—not just the current output batch. ROOT's eager metadata loading is evidence of one implementation, not a mandatory froot policy.

## Packing, compression, and integrity are separate layers

Pages are compression units; packing transforms restart per page. Payload integers are little-endian. Compression supports zlib, legacy deflation, LZMA, LZ4, and Zstd, with chunks representing at most 16 MiB. [Binary specification, Basic Types, Compression Block, and Column Description](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

ROOT's column packing supports splitting bytes, delta encoding for offsets, zigzag encoding for signed integers, casts, and byte swapping. These transformations are separate from compression. [ROOT 6.40 RColumnElement.hxx source, encoding helpers](https://root.cern.ch/doc/v640/RColumnElement_8hxx_source.html).

The fundamental field implementation configures physical bit widths for truncated floats and bit width plus value range for quantized floats. [Tagged RFieldFundamental.hxx](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/inc/ROOT/RField/RFieldFundamental.hxx#L373).

The decompressor treats equal stored/uncompressed lengths as an uncompressed block; otherwise it processes successive ROOT compression chunks and checks their sizes and decoded lengths. [Tagged RNTupleZip.hxx, RNTupleDecompressor](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/inc/ROOT/RNTupleZip.hxx#L94).

The source/sink implementation verifies optional XXH3 checksums over sealed page data before unpacking, and can preload unpacked pages independently of application values. [Tagged RPageStorage.cxx, VerifyChecksumIfEnabled and UnzipClusterImpl](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/src/RPageStorage.cxx#L85).

**Inference:** compression codecs may be reusable with classic ROOT I/O, but RNTuple's column packing and page metadata require their own codecs. Bit-packed, split, quantized, or compressed payloads cannot be promised as direct borrowed Rust slices from the file. “Zero copy” needs an explicit level: file bytes, unpacked cached pages, or logical batches. Lossy stored representations also need a writing policy and round-trip definition.

## Streaming writes require a finish operation and a memory policy

ROOT's writer serializes an entry into column page buffers; physical writes may be deferred. It distinguishes flushing columns, flushing/committing clusters, and committing the dataset. `FlushColumns` may compress without writing under buffered mode. Final commit expires the model, and later fills fail. Limited model updates can add fields, but cannot add streamer fields. [ROOT 6.40 RNTupleWriter reference](https://root.cern.ch/doc/v640/classROOT_1_1RNTupleWriter.html).

ROOT exposes page-buffer, page-size, and cluster-size controls. Its default maximum page is 1 MiB; target compressed cluster size is 128 MiB, and maximum uncompressed cluster size is 1280 MiB. Total writer memory exceeds the page-buffer budget because compressed buffers and other allocations also count. Buffered writing reorders pages to group columns and coalesces writes. Checksums permit identical-page deduplication. These are configurable implementation defaults, not universal storage requirements. [ROOT 6.40 RNTupleWriteOptions reference](https://root.cern.ch/doc/v640/classROOT_1_1RNTupleWriteOptions.html).

**Inference:** incremental writing is feasible without retaining an entire dataset. It still needs an explicit fallible finish step, a metadata-growth strategy, and limits that cover all buffers. Flushing payload alone does not establish a normally readable, finalized file or crash recovery. Fixed-schema streaming and adding fields during a write are different capabilities; the first can be implemented without promising the second. Identical page locators must not be mistaken for accidental duplicate metadata or uniquely owned byte ranges.

## Native records and ROOT-streamed object fields differ materially

The tagged native class implementation checks splittability and rejects unsupported custom member streamers. `RStreamerField` instead invokes the ROOT class streamer into a buffer, appends its bytes to a byte column, and stores cumulative byte ends in an index column. Reading retrieves that byte interval and invokes the streamer. It carries class version/checksum and registers extra StreamerInfo before reading. This native-record path and byte-stream path are distinct even when they describe the same logical class. [Tagged RFieldMeta.cxx, EnsureValidUserClass and RStreamerField](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/src/RFieldMeta.cxx#L1300).

**Inference:** the Rust streamer extension mechanism remains relevant to RNTuple. A registered Rust implementation can decode such objects after the RNTuple layer retrieves the blob; arbitrary custom C++ code cannot be inferred from byte-column structure. A field with native member columns can support member projection; a streamed object generally requires its entire serialization interval to decode a member. The logical schema should identify opaque/streamed values explicitly and separate discovering a field from being able to materialize it. Support for native RNTuple classes does not imply support for every class ROOT can stream.

## Containers and linked attributes have their own boundaries

The ROOT embedding stores envelopes/pages in non-indexed RBlob keys, reached through locators rather than directory enumeration. Payload ordering is unrestricted. [Binary specification, ROOT-file embedding](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

The file implementation serializes the classic anchor in big-endian fields, writes its checksum, and publishes it at commit. It handles blobs exceeding the maximum key size. It also implements a bare container with an `rntuple` magic and its own header; the internal writer describes bare mode as intended for testing. Creating a simple new ROOT container can avoid libRIO, while updating a file or combining more objects uses the full file implementation. [Tagged RMiniFile.cxx](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/src/RMiniFile.cxx#L586), [tagged RMiniFile.hxx](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/inc/ROOT/RMiniFile.hxx#L243).

Linked attributes are independently stored RNTuples. They forbid nested attribute sets, projected fields, and ROOT-streamed object fields. Names are nonempty and distinct; `__` names are reserved. [Binary specification, Linked Attribute Sets](https://root.cern.ch/doc/v640/md_tree_2ntuple_2doc_2BinaryFormatSpecification.html).

Attribute schema 1.0 wraps the user's fields in `_userData`, alongside `_rangeStart` and `_rangeLen`. [Tagged RNTupleAttrUtils.hxx](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/inc/ROOT/RNTupleAttrUtils.hxx#L16). The writer associates an attribute entry with the range accumulated between range creation and commit. [Tagged RNTupleAttrWriting.cxx](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/src/RNTupleAttrWriting.cxx#L114). The reader rejects an unsupported major attribute-schema version and loads/sorts the stored ranges. [Tagged RNTupleAttrReading.cxx](https://github.com/root-project/root/blob/v6-40-04/tree/ntuple/src/RNTupleAttrReading.cxx#L24).

**Inference:** froot can share a file/range-storage layer with TTree, but should keep RNTuple container discovery, anchor parsing, envelope parsing, and column decoding distinct from classic object streaming. A bare RNTuple container is an optional compatibility target, not evidence that all ordinary ROOT-file objects fit there. Attributes need range associations and their own schema validation; flattening them into a universal UserInfo list would discard meaning.

## Design implications and remaining questions

The following are **inferences to bring into decisions**, not settled interfaces:

| Potential shared logical concept | Storage detail that must remain expressible |
| --- | --- |
| Event range and projected fields | RNTuple structural offsets/aliases and TTree branch dependencies differ. |
| Records, primitives, and variable collections | Type identity, version, lossy representation, and unsupported fields remain inspectable. |
| Typed materialization and dynamic inspection | Native column mapping and streamed byte objects need separate capabilities. |
| Batch ownership and memory budget | Page/cache lifetimes and oversized events require explicit policy. |
| Incremental new-file writer | Dataset finish and file-container publication remain fallible operations. |
| Dataset-associated metadata | TTree UserInfo, RNTuple range attributes, and directory named objects retain separate meanings. |

Questions that this factual investigation leaves open:

1. Which RNTuple epoch/features, producer versions, column representations, and native/streamed field families define the later milestone? Is bare-container or epoch-0 support wanted?
2. How does the shared schema preserve normalized source type names, aliases, field/type versions, and unknown top-level fields without imposing C++ memory layout?
3. What are the explicit conversion, precision, missing/deferred-value, and opaque-preservation policies?
4. Does a batch budget limit decoded bytes, total live memory, or both; what happens when one event exceeds it, and when callers retain previous batches?
5. Which attribute range behaviors and schema versions must round-trip? Which producer API will generate the fixtures, given ROOT's writer limitations?
6. Is schema extension during streaming necessary, or can initial writing keep a fixed schema? What guarantees are expected after errors or interrupted finalization?

The pinned oracle should validate native nested collections, boundaries across pages/clusters, projected reads, changed representations, deferred columns, low-precision floats, checksummed/deduplicated pages, streamed objects, attributes, and finalization as applicable to the chosen contract. That is a proposed acceptance-corpus direction, not a claim that those fixtures already exist. Current-spec features absent from ROOT 6.40.04 need a different producer or a separately justified validation method.
