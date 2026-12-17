# Extended TTree workload benchmarks

This matrix extends the [primitive TTree reference](../ttree_primitives/README.md)
with the TTree workloads from [#67](https://github.com/denehoffman/froot/issues/67).
These measurements are informative shared-runner samples. Release thresholds
and reference-machine calibration are tracked separately.

| Workload | Source and selected values |
| --- | --- |
| Jagged startup and sustained | ROOT-generated shared-counter arrays with empty rows and varying lengths. The full read consumes both arrays and the projection consumes one array plus its counter. |
| Physics | Pinned split and unsplit `TLorentzVector` branches and objectwise vector collections. Full reads consume four coordinates, and the projection selects energy. |
| Clones | Pinned dense objectwise, memberwise, split, and sparse objectwise inputs. Results include slot positions, occupancy, and the requested coordinates. |
| Automatic and custom classes | Pinned inherited/nested `RunEvent` and both handwritten `ExternalRecord` versions. The projection selects one scalar, with enclosing object reads where the layout requires them. |
| Metadata | A generated `UserInfo` list and generated directory inventories with two cycles per key. The latter loads and copies `TObjString` values by key name and cycle. |
| Mixed | A finalized file with jagged collections and `UserInfo`. The mixed projection reads one collection and the list. The write copies both collections and the list. |

Full scans consume all values declared by each profile. Small pinned sources
are scanned repeatedly through one file owner with a fresh batch reader on
each pass. ROOT can retain active branch baskets across passes even with its
direct TTree read cache disabled. The sustained jagged file and growing
directory inventory exercise actual larger files. The owned profiles copy the selected row values
into a per-row container before reducing them inside the measured interval.
ROOT and froot can decode an enclosing object to deliver the requested member
projection when independent physical members are unavailable.

The separate filter workflow uses compiled RDataFrame actions over
`RVec<int>`. It drops rows with fewer than two ids and reduces every remaining
array value. The filter and counter-only digests are independent of visit order,
so ROOT implicit multithreading can be compared with the ordered worker paths.
The counter profile also runs froot's qualified primitive parallel reader with
two workers, a 4 MiB in-flight bound, and a read cap four times the generation
basket target. The report records RDataFrame's actual slot count. RDataFrame
uses its internal caching defaults. Worker-local source bytes are unavailable
from the initial `TFile` counter. [ROOT RDataFrame reference](https://root.cern.ch/doc/v640/classROOT_1_1RDataFrame.html)

The uproot worker uses Awkward offset and value arrays for jagged reads, reads
the supported primitive split physics leaves, and traverses `TObjString` key
cycles through uproot's directory interface. It writes explicit TTrees with
`mktree` and a shared counter for Awkward records. The report distinguishes
qualified operations from missing equivalent class, layout, and metadata
adapters. Every profile has a compiled ROOT read check. [uproot TTree writing](https://uproot.readthedocs.io/en/stable/uproot.writing.writable.WritableTree.html)

## Timing and validation

Read timing starts before file open and ends after the final verified reduction.
Generated jagged and directory sources also have independently calculated
results. Raw and zlib write timing starts before opening the source and includes
streaming decode, creation of a new file, finalization, file synchronization,
and destination close. Source teardown follows the sample. These profiles use
file-sync completion. The independent ROOT
worker reopens each output, checks its finalized extent, compression settings,
actual basket or object-key encoding, schema or class target, and the same
reduction before the sample qualifies. The zlib profile allows raw fallback
for individual records. Sparse collection write validation also compares
the contained class, name, lower bound, and collection and element IDs.
For the generated catalog, the copy contract is the directory, class, key
name, cycle, and string bytes. Writer-specific key titles are outside that
contract.

The runner records every sample, validation failures, all profile selections,
dependency and source hashes, machine and storage configuration, logical value
bytes, reported source bytes, ROOT basket bytes where available, fresh-process
peak RSS, and separate source and destination owner peaks for froot. Before
each trial it pre-reads the source as a warm-cache attempt. Engine order rotates
between trials. Process launch, runtime imports, fixture generation, and writer
output verification occur outside the measured intervals. Dictionary loading
and other lazy setup triggered by opening and decoding a file are timed.
The mixed reduction counts the opened `UserInfo` list as one extra operation
alongside the actual event rows. Its writer receipt reports the event count.

## Run

Use the pinned Nix shell and the same Python dependencies as the primitive
benchmark. The `LD_LIBRARY_PATH` setting lets its wheels find the shell C++
runtime. `--profiles` can rerun a named subset, and the report records that
selection. The report retains invalid samples and baseline failures.

```sh
nix develop
bench_python_dir=$(mktemp -d)
uv venv "$bench_python_dir/venv"
uv pip install --python "$bench_python_dir/venv/bin/python" -r benchmarks/ttree_primitives/requirements.txt
bench_cxx_library=$(c++ -print-file-name=libstdc++.so.6)
LD_LIBRARY_PATH="${bench_cxx_library%/*}${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
  "$bench_python_dir/venv/bin/python" -B benchmarks/ttree_matrix/matrix.py \
  --output "$bench_python_dir/ttree-matrix.json"
```

For a short replay use `--trials 1 --startup 49 --sustained 513 --repeats 1
--batch 64`. The default startup and sustained sizes are 97 and 24,601 events,
with up to 4,096 named objects in the growing catalog.

## Shared-runner results

Two fresh trials per configuration qualified across all 16 profiles. The run
contains 212 read samples and 96 writes independently reopened with ROOT.
The [complete report](shared-run.json) records the samples, fixture hashes,
observed output encodings, machine configuration, and validation results.
