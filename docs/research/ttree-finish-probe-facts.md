# Primitive TTree finish probe: fixed-profile wire facts

Research date: **2026-10-12**. Inputs to [Validate bounded-memory TTree pipeline feasibility with a throwaway prototype](https://github.com/denehoffman/froot/issues/16). Source evidence is pinned to ROOT **6.40.04**, tag `v6-40-04`, commit `1211eda93010f26710eafd527d1e66921bffdf8e`. Local producer and independent reader report ROOT `6.40.04`. Related prerequisites: [TTree pipeline facts](ttree-pipeline-facts.md) and [writer lifecycle facts](writer-lifecycle-facts.md).

This note establishes an annotated, fixed-schema metadata fixture and its wire layout. It does **not** establish a general Rust TTree serializer, generic schema generation, compressed metadata finishing, or a bounded-memory writer for arbitrary source schemas. The parent prototype separately supplies the Rust basket writer, replay/patch finish path, and allocation accounting. No production source, Cargo manifest, dependency installation, commit, push, or issue mutation was performed for this research.

## Persisted branch indexes and counters

**Fact:** current `TBranch` has class version **13** and uses `WriteClassBuffer` for its persistent members. The write streamer temporarily changes `fMaxBaskets` to `max(fWriteBasket + 1, 10)` and removes empty or already persisted baskets from the embedded `fBaskets` list. It restores the in-memory capacity and basket pointers afterward. The read streamer uses `ReadClassBuffer` for versions greater than 9, restores leaf/branch links and transient state, and only applies an index-capacity repair when `fWriteBasket >= fMaxBaskets`. It does not reconstruct the ordinary current numeric basket index from basket payloads. [Member declarations and class version](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/inc/TBranch.h#L127-L152), [read streamer](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/src/TBranch.cxx#L2967-L3024), [write streamer](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/src/TBranch.cxx#L3189-L3215).

The persistent fields needed for this probe are `fWriteBasket` (32-bit integer), `fMaxBaskets` (32-bit integer), and `fEntryNumber`, `fEntries`, `fTotBytes`, `fZipBytes` (64-bit integers). `fFirstEntry` remains zero in the fixture. Each of the three arrays persists `fMaxBaskets` elements: `fBasketBytes` is 32-bit; `fBasketEntry` and `fBasketSeek` are 64-bit. A serialized non-null array has its presence byte before the data; this fixture has presence byte **1** for each array. [Persistent declarations](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/inc/TBranch.h#L127-L152).

**Fact:** after writing a basket, ROOT records its `GetNbytes()` and `GetSeekKey()`, adds `GetObjlen() + GetKeylen()` to branch and tree `fTotBytes`, and adds the returned stored byte count to branch and tree `fZipBytes`. It advances `fWriteBasket` and stores the next first-entry value in `fBasketEntry[fWriteBasket]`. Thus a finished branch with `n` persisted baskets uses indexes `[0,n)` for lengths/seeks, and entries `[0,n]` with a terminal total-entry sentinel. For this probe's uncompressed baskets, stored length and `objlen + keylen` are equal. [Write updates](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/src/TBranch.cxx#L3233-L3275), [uncompressed write path](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/src/TBasket.cxx#L1362-L1372).

**Inference, checked by the experiment below:** the fixed fixture may retain serialized `fMaxBaskets = 128` while Rust patches `fWriteBasket` to the actual basket count below 128. This relies on ROOT's current read path accepting sufficient capacity, rather than requiring its writer's usual minimal capacity. Unused length/seek/entry slots must be cleared; the terminal entry slot must be set. The number **128** is an experiment fixture capacity, not a proposed froot policy.

## Exact primitive basket framing

The admitted schema is tree `events`, branches `x/D` and `y/I`, with no compression, variable-length leaves, offset maps, reduced precision, object references, or custom event streamers. Integers and doubles use ROOT's big-endian primitive wire encoding. ROOT's branch fill path sets a fixed basket's `fNevBufSize` to the byte size of an entry when there is no entry-offset table; basket entry positioning then uses `fKeylen + entry * fNevBufSize`. [Byte-order routines](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/core/base/inc/Bytes.h#L16-L35), [fixed entry size](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/src/TBranch.cxx#L903-L909), [entry position](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/src/TBasket.cxx#L227-L236).

The ROOT producer oracle generated **70-byte headers** for these branch/tree names. Basket seeks use the large TKey layout even though the enclosing file uses the small-file header. Basket TKey version is **1004**; its TBasket header version is **3**. The following offsets are relative to each basket's start and are valid only for these exact names and this header profile. [Basket constructor](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/src/TBasket.cxx#L62-L92), [key wire fields](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/io/io/src/TKey.cxx#L1353-L1479), [basket streamer](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/src/TBasket.cxx#L1110-L1137).

| Byte offset | Width | Field / fixed-profile value |
|---:|---:|---|
| 0 | 4 | `fNbytes = 70 + primitive payload bytes` |
| 4 | 2 | TKey version `1004` |
| 6 | 4 | `fObjlen = primitive payload bytes` |
| 10 | 4 | ROOT packed timestamp; fixture uses reproducible timestamp |
| 14 | 2 | `fKeylen = 70` |
| 16 | 2 | basket cycle `0` |
| 18 | 8 | fresh basket absolute file seek |
| 26 | 8 | parent directory seek `100` |
| 34 | 8 | one-byte length plus `TBasket` |
| 42 | 2 | one-byte length plus `x` or `y` |
| 44 | 7 | one-byte length plus `events` |
| 51 | 2 | TBasket version `3` |
| 53 | 4 | buffer size `32000` (must cover admitted basket size) |
| 57 | 4 | `fNevBufSize`: `8` for x, `4` for y |
| 61 | 4 | `fNevBuf`: entry count in this basket |
| 65 | 4 | `fLast = 70 + primitive payload bytes` |
| 69 | 1 | header-only flag `0` |
| 70 | variable | contiguous big-endian primitive values |

**Observed:** a three-entry ROOT oracle basket had `(seek,keylen,nbytes,objlen,nevbufsize,last)` equal to `(268,70,94,24,8,94)` for x and `(362,70,82,12,4,82)` for y. It had no entry-offset tail. This C++ oracle establishes a framing comparison, not Rust writer evidence.

## Fixed-profile metadata bootstrap and file finishing

The producer makes a ROOT-owned schema fixture with no event data, temporarily sets `fWriteBasket = 127`, expands branch arrays and the basket object list, and assigns distinct numeric sentinels before ROOT serialization. The streamer therefore writes 128 numeric index slots. The annotator locates **full 128-element serialized sentinel sequences**, rather than relying on C++ member offsets or ambiguous four-byte searches. C++ reflection is used only to set producer fields; the Rust-facing manifest contains serialized byte offsets. The fixture's placeholder counters/seeks are not an event dataset and must be replaced before readback.

For the default `/tmp` output directory, the fixture is **21,204 bytes**. Tree class version is **20**, branch class version is **13**. The ordinary TTree key is at **256**, has **75-byte key header**, and has **6,081 total bytes**. Its object buffer is uncompressed. The StreamerInfo key is at **6,337** and is **14,650 bytes**. These absolute positions depend on the producer's stored file name and schema; regenerating under a different directory requires rerunning the annotator.

**Fact:** ordinary TTree writing uses `WriteClassBuffer`; ROOT class/object byte counts and reference maps belong to that serialized representation. A fixed-size patch leaves existing object byte counts, class tags, references, branch/leaf schema bytes, and StreamerInfo bytes at their original buffer offsets. It therefore avoids designing a general class-buffer encoder. This reasoning does not extend to inserting/removing serialized bytes or introducing a different object graph. [TTree write streamer](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/tree/tree/src/TTree.cxx#L9898-L9908), [byte-count patching](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/io/io/src/TBufferFile.cxx#L319-L355), [object/class maps](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/io/io/src/TBufferFile.cxx#L2630-L2726).

**Fact:** ROOT separately stores the directory key list, directory locator, free records, file header, and StreamerInfo locator. `WriteKeys` emits the key count and serialized key headers; the directory streamer stores the key-list seek and size. `WriteHeader` writes `fEND`, free-record and StreamerInfo seeks/sizes, compression, and UUID; `WriteStreamerInfo` writes its own key and sets its locator. [Key-list writer](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/io/io/src/TDirectoryFile.cxx#L2190-L2229), [directory streamer](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/io/io/src/TDirectoryFile.cxx#L1741-L1848), [file header](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/io/io/src/TFile.cxx#L2668-L2718), [schema key](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/io/io/src/TFile.cxx#L3491-L3582), [free-record reader](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/io/io/src/TFree.cxx#L164-L177).

The narrow replay path creates a **new output file**, copies the fixed fixture prefix, appends fresh baskets at the bootstrap EOF, patches counters and indexes in the copied tree object, then patches the small-file header `fEND` at **12** and the single free tail's first available byte at **21,196** to the new EOF. Tree/key/schema/directory positions and lengths remain valid because all tree patches are fixed-width and appended baskets do not relocate the prefix. The fixture's directory streamer begins at **196**, its key-list size is at **206**, and its key-list seek is at **222**. The key-list record at **20,987** contains one copied TTree key header at **21,055**. Free record key is at **21,130**; its last-free-byte field at **21,200** remains the fixture's `2,000,000,000`. This experiment is restricted to small files and does not validate UPDATE mode or large-file rollover.

## Experiments and reusable scratch artifacts

Support sources are preserved under `docs/prototypes/ttree-pipeline-feasibility/` (locally ignored prototype directory):

- `froot_finish_profile.C`: regenerate the ROOT metadata fixture and sentinel marker list; accepts an output directory, default `/tmp`.
- `froot_finish_annotate.py`: validate header version/EOF/compression, tree key size/self-seek/object byte count, tree and branch class versions, all index-array sentinels/presence bytes, capacities, directory locator/key count/copied tree-key seek, schema record size, and the single free tail; emits `name absolute_byte_offset element_width element_count`.
- `froot_finish_basket_oracle.C`: small ROOT-produced primitive basket framing oracle.
- `froot_finish_layout_check.py`: **Python-only scratch framing check**, explicitly not a Rust writer proof.
- `froot_finish_readback.C`: independent ROOT readback of output path and expected row count, using `x = i + 0.5`, `y = i + 10`. It checks every value, branch/tree entries and byte counts, every basket seek/length/entry boundary, no zombie/recovery, and logical EOF equal to physical size.
- `froot-finish-profile.offsets`: the numeric manifest for the default `/tmp` fixture.

Regeneration commands (run from the repository root):

```sh
rtk proxy direnv exec /home/dene/research/froot root -l -b -q docs/prototypes/ttree-pipeline-feasibility/froot_finish_profile.C
rtk proxy python3 docs/prototypes/ttree-pipeline-feasibility/froot_finish_annotate.py /tmp
```

**Observed framing check:** Python wrote new x/y baskets and patched the generated fixed fixture into `/tmp/froot-finish-layout-check.root`. Independent ROOT readback reported x basket seek **21,204**, stored bytes **94**; y basket seek **21,298**, stored bytes **82**; and `READBACK_OK ROOT=6.40.04 entries=3 tree_bytes=176 END=21380 SIZE=21380`. No C++ producer filled or wrote those output baskets. This observation validates the fixture/layout path only; the parent Rust run is the evidence required for Rust basket writing, replay finishing, and memory accounting.

The fixture is a source-schema bootstrap artifact, not a metadata spill mechanism. Its existing schema/class-map bytes are explicitly outside the general serializer proof. A successful parent Rust run demonstrates the admitted fixed profile, fresh primitive data and indexes, and its measured accounting; it cannot establish arbitrary TTree writing, arbitrary metadata graphs, compression support, or constant metadata size as event/basket counts grow.
