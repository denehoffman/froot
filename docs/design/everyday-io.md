# Everyday ROOT file I/O

The everyday interface starts with a file and a stored name. A caller can
read one value per entry, process a batch, or keep selected rows in a new
file. The typed examples below show the target interface.

## Open a file and select a dataset

```rust
let file = froot::open("run.root")?;
let tree = file.tree("events")?;
let ntuple = file.rntuple("hits")?;
```

Opening a local file uses the existing automatic owner budget. The
options-bearing reader and writer interfaces remain available for explicit
budgets, cache policy, registries, custom sources and destinations, and
durability. Keep source interpretation and checked preparation in the
existing format engines. [Architecture decision](../adr/0001-shared-model-and-extension-seams.md)

Ordinary names take strings. A caller with a non-UTF-8 stored name can pass
the original bytes. Lookup compares exact stored names. Dots, slashes, and
semicolons are literal bytes in a name. Ordinary lookup selects the latest
key cycle, and exact-cycle lookup uses the key catalog.

## Iterate over entries and batches

TTree uses `branch` on both the tree and its batches. RNTuple uses
`field` in the same places. The two interfaces use the same retained
`EventBatch` and checked value views underneath.

```rust
for row in tree.rows()? {
    let row = row?;
    let energy = row.get::<f64>("energy")?;
    println!("{}: {energy}", row.entry());
}

for energy in tree.branch::<f64>("energy")? {
    process_one(energy?);
}

for batch in tree.branch::<f64>("energy")?.batches()? {
    process_slice(batch?.as_slice());
}

for batch in ntuple.field::<f64>("energy")?.batches()? {
    process_slice(batch?.as_slice());
}
```

A typed RNTuple field is also directly iterable, and `ntuple.rows()`
uses the same row syntax as `tree.rows()`. Type checks preserve the
stored type and report a mismatch as an error. A branch with multiple
leaves can be inspected as a record. Leaf and nested field selection use
explicit names within that record.

A standalone branch or field reader prepares just the named selection and
its storage dependencies. For a multi-value workflow, the caller can make
an explicit projection and iterate its rows or batches.

```rust
let selected = tree.select(["event_id", "energy"])?;
for batch in selected.batches()? {
    let batch = batch?;
    let ids = batch.branch::<u64>("event_id")?;
    let energies = batch.branch::<f64>("energy")?;
    process(ids, energies);
}
```

The matching accessor on an RNTuple batch is `batch.field::<T>(name)`.
Selected data is aligned by original entry number, even when the stored
baskets, pages, or clusters have different boundaries. Row iteration
streams over the batch reader. A returned row retains its backing batch
and uses that storage for all value access. A caller can release rows or
batches as it goes, and retained storage stays charged to the file owner.
Batch sizing is automatic for everyday reads. Setup and iteration errors
stay fallible. [Projection and ownership design](projected-batch-access.md)

## Write selected rows with a source schema

```rust
let source = input.tree("events")?;
let mut output = froot::create("skim.root")?;
let mut skim = output.create_tree("events", source.schema())?;

for row in source.rows()? {
    let row = row?;
    if passes_selection(&row, &mut counters)? {
        skim.append(&row)?;
    }
}

output.finish()?;
```

For RNTuple, open with `input.rntuple("events")` and declare the target
with `output.create_rntuple("events", source.schema())`. The normal Rust
loop gives the caller room for analysis, counters, and several cuts.

The source schema supplies the stored names, types, and shape information
for all output rows. The writer resolves the required structure and
prepares a compatible writable layout before accepting entries. For
example, counted TTree arrays still need their counter dependency.
An unsupported branch or field produces an error identifying the
affected path. A row from an incomplete selection cannot satisfy the
full schema. Accepted rows stay in append order, and an empty selection
can finalize with its declared schema. The file writer owns publication
and protects an existing destination by default. [Writer lifecycle](new-file-writing.md)

Dataset creation from a schema describes the main entries. Copying
TTree UserInfo, named objects, or linked RNTuple attribute sets is a
separate operation. A filtered RNTuple attribute copy needs to map the
original owner ranges onto output entry numbers. [Metadata design](metadata-access.md)
[RNTuple attribute design](rntuple-milestone.md#owner-integrated-linked-attributes)

## Navigate directories and stored objects

The file handles lookup at the root directory. A child directory offers
the same named lookups. `keys()` discovers stored names, cycles, and
classes before a caller asks for a decoded payload.

```rust
let analysis = input.directory("analysis")?;
let plots = analysis.directory("plots")?;
let pt = plots.object::<TH1D>("pt")?;

let mut output = froot::create("plots.root")?;
output
    .create_directory("analysis")?
    .create_directory("plots")?
    .write_object("pt", &pt)?;

// Reopen a directory that already exists in this output file.
output
    .directory("analysis")?
    .directory("plots")?
    .write_object("pt_selected", &selected_histogram)?;

output.finish()?;
```

`directory` looks up an existing directory. `create_directory` declares
a new one on the open file writer. Writing into an already finalized
file would require a future update workflow.

`object::<T>` and `write_object` use the same type and codec machinery
for all admitted named objects. They resolve class and version before
decoding or writing. Histogram types use ROOT class names such as
`TH1D` and `TH2F`. They share axis and bin handling and retain the native
content type. [Named object layouts](../book/reference/objects.md#typed-named-objects)
lists the qualified classes and versions.

## Implementation order

[Tracking issue](https://github.com/denehoffman/froot/issues/98)

The TTree and RNTuple iteration APIs have a [guide chapter](../book/guide/iteration.md).

1. [TTree row, branch, and batch iteration](https://github.com/denehoffman/froot/issues/99)
2. [RNTuple row, field, and batch iteration](https://github.com/denehoffman/froot/issues/100)
3. [Schema-based TTree skimming](https://github.com/denehoffman/froot/issues/101)
4. [Schema-based RNTuple skimming](https://github.com/denehoffman/froot/issues/102)
5. [Directory navigation and writing](https://github.com/denehoffman/froot/issues/103)
6. [Typed named-object reads and writes](https://github.com/denehoffman/froot/issues/104)
7. [A pinned-ROOT `TH1D` round trip](https://github.com/denehoffman/froot/issues/105)

Use ROOT-free public-interface tests for defaults, errors, and retained
values. Where a ticket adds a writer target or layout, independently
reopen its output with pinned ROOT 6.40.04. Each slice updates the mdBook
example and API documentation for the behavior it delivers.
