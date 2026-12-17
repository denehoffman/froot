# Read plans and batch limits

[Rows and batches](../guide/iteration.md) choose batch sizes for you.
Prepare a read plan when you need a particular entry range, smaller
batches or only part of a nested record. The file's memory limit covers
all its readers and any batches you still hold.

## Set explicit TTree read options

This reader scans the branch named `value.I`. The dot is part of the name.
Each batch contains at most six rows and targets 24 bytes of decoded values.
The 32 KiB file budget also covers metadata and complete baskets, so it
must be larger than the batch target.

```rust
use froot::{ReadOptions, RootFile};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_i32/events.root");
let file = RootFile::open(path, ReadOptions::with_budget(32_768)?)?;
let tree = file.tree("events")?;
let field = tree.schema().field_named(b"value.I")?.ok_or("missing value.I")?;
let plan = tree.prepare(&field)?;
let mut reader = plan.reader(0..tree.entries(), 6, 24)?;
for result in reader.batches() {
    let batch = result?;
    let values = batch.column(&field)?.as_i32()?;
    for (row, value) in values.iter().enumerate() {
        println!("{}: {value}", batch.entry_at(row)?);
    }
}
# Ok(())
# }
```

For in-memory data, substitute `RootFile::from_source` with a
[`MemorySource`](resources.md). Field handles belong to one schema.
Opening the same tree again gives you a new schema, so look up the
field again. A field with `shape() == None` has no supported interpretation.
Selecting it returns `Unsupported`.

A scalar leaf can be a Boolean, an 8-, 16-, 32- or 64-bit integer of either
sign, or an ordinary `f32` or `f64`. Fixed arrays keep all dimensions, even
axes of length one. Multiple leaves in a branch form a record. A single leaf
whose name differs from its branch also becomes a record member. Counted
arrays read the stored counter automatically. Select the counter explicitly
to include it in the output.

## Read a list of TTree entries

`rows_for` and `batches_for` accept a borrowed slice of zero-based `u64`
entry numbers. Call either on the tree for complete events or on the
result of `select` for a projection. An empty slice selects nothing.
Duplicates, decreasing numbers and out-of-range entries return
`InvalidRequest` before iteration.

```rust
# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_projection/events.root");
# let file = froot::open(path)?;
# let tree = file.tree("events")?;
let selected = tree.select(["x", "y"])?;
for batch in selected.batches_for(&[3, 12, 1800])? {
    let batch = batch?;
    let y = batch.branch::<f64>("y")?;
    for (&entry, &value) in batch.entries().iter().zip(y) {
        assert_eq!(value, entry as f64 + 0.25);
    }
}
# Ok(())
# }
```

The caller owns the entry list. A `SelectedTreeBatch` keeps a copy of
its own entry numbers within the file's memory budget. `batch.row(i)`
takes a position in the compact batch. Its `entry()` method returns the
original tree entry. If the list is large, you can pass it in chunks.
Separate calls start independent scans and may reread a shared basket.

Each required branch has its own basket boundaries. The scan skips baskets
with no selected entries. A matching basket is read and decompressed in
full and its framing and offset table are checked. Only selected entry
payloads are decoded. Preparing a `TClonesArray` branch can also read its
first basket for the element class. Resident baskets are already part of
the loaded tree. A cut that keeps one event in each basket can therefore
save substantial decoding work while reading the same number of bytes.

## Lazy tree views

A `TreeView` describes the output schema and how to find each value in
the input. `tree.group("n")?` takes one element from each branch counted by
that exact leaf. An array like `hits[n][3]` contributes a fixed array of
three values. Its original order and inner dimensions are preserved.

| Method | Effect |
| --- | --- |
| `repeat(["run", "event"])` | Copy the same event fields into each group member. |
| `entry("source")` | Add the original zero-based tree entry as a `u64`. |
| `index("slot")` | Add the original zero-based group position as a `u64`. |
| `at_index("tracks")` | Use the group position as the slot in `tracks`. |
| `lookup("tracks", "track_id")` | Use the stored integer `track_id` as the slot in `tracks`. |
| `lookup_as("proton", "tracks", "p")` | Use slot `p` in `tracks` and name the result `proton`. |
| `select(["source", "proton"])` | Keep only the named output fields, in order. |

Lookups resolve both source names in the original tree. An event scalar
selects the same slot for each group member. An index array sharing the
group counter can select a different slot for each member. Negative or
out-of-range indices and empty slots return an error when accessed. A
lookup always stays within one input entry.

For a flat input with one candidate per entry, start with `select`.
Here `p` and `q` are scalar indices into one collection. The indices are
needed to read the vectors and are omitted from the output.

```rust,no_run
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let file = froot::open("input.root")?;
# let tree = file.tree("events")?;
let flat = tree.select(["event", "chi2"])?
    .lookup_as("proton", "tracks", "p")?
    .lookup_as("pion", "tracks", "q")?;

let mut output = froot::create("selected.root")?;
let mut skim = output.create_tree("events", flat.schema())?;
for row in flat.lazy_rows()? {
    let row = row?;
    if !(0.0..50.0).contains(&row.get::<f32>("chi2")?) {
        continue;
    }
    if row.get::<f64>(["proton", "fE"])? >= 1.0 {
        skim.append(&row)?;
    }
}
output.finish()?;
# Ok(())
# }
```

`row.get::<froot::TLorentzVector>("proton")?` returns the full vector.
Use `row.record("proton")?` for structural access or `row.array("hits")?`
for a borrowed primitive slice. A lazy row keeps the file borrowed. Save
the values you need if they must outlive the file.

A basket is still read and decompressed as a unit. Preparing a
`TClonesArray` can read its first basket to identify the contained class.
For individually framed objects, froot checks the slot boundaries and
decodes requested slots. It can read a direct scalar member of a
conventional record by skipping other framed members. Unrequested
payloads may remain unvalidated. Memberwise and split collections can
require decoding all the slots of a requested event. Use the batch API
for scans that use most fields of every entry.

## Prepare nested selections and mappings

`TTree::prepare_projection(&[field_a, field_b])` prepares multiple fields in
caller order. Use the projection's schema to find output handles and its
`explain()` iterator to inspect each field's physical branches. The same
`EventBatch` exposes all selected columns and original entry coordinates.
`prepare_mapping` can bind a typed view to any projected field. Per-field
source handles and class evidence are available through `source_field_for`
and `source_class_for` on the batch.

`TTree::prepare_members` selects paths relative to one top-level field. Pass
one stored name per path segment. An embedded record and its member are two
segments, even when the physical branch name contains dots.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_projection/events.root");
# let file = froot::open(path)?;
# let tree = file.tree("events")?;
let p4 = tree.schema().field_named(b"p4")?.ok_or("missing p4")?;
let plan = tree.prepare_members(&p4, &[&[b"fP", b"fX"], &[b"TObject", b"fUniqueID"]])?;
if plan.explain().decodes_enclosing_object {
    println!("Reading p4 requires decoding the entire object");
}
# assert!(plan.explain().decodes_enclosing_object);
# Ok(())
# }
```

Bind dynamic handles and typed mappings against `plan.field()`. The projected
schema preserves bases, fixed dimensions, collection offsets, and sparse slot
validity. `plan.explain().branches()` lists the physical branches and any count
dependencies. `plan.explain().decodes_enclosing_object` indicates when decoding
includes the whole object. Use `tree.combine_prepared([plan, other_plan])` to
read several prepared selections together and bind against the combined schema.

## Basket reuse and batch lifetime

A batch can cross basket boundaries. The reader checks that all branches
cover the same entries before returning the batch. For split collections it
keeps only the requested member bytes as it moves between baskets.

When a TTree basket spans batches, `rows()`, `batches()` and scalar branch
iteration can reuse its decoded bytes. Each scan can retain up to 1 MiB
of baskets and cache bookkeeping within the file's memory budget. This
avoids fetching and decompressing the same basket for each batch.

For explicit control, `PreparedProjection::reader` disables caching and
`reader_with_cache` retains recently used baskets up to a caller-specified
byte target. Under memory pressure the reader releases its cache and retries
the same entries before reducing the batch size.

An `EventBatch` owns its decoded columns and original entry range. Accessing a
column does no further I/O. Cloning a batch shares its memory charge. Batches
can outlive the reader and file without keeping whole baskets alive. An empty
tree yields no batches, and the last batch can be shorter than the rest.

Use `metadata_classes()` on a schema or field to inspect the class names,
versions and checksums that describe its storage. A `TLeafI` still gives
you an `i32` value. An absent checksum is `None`. Version-zero frames keep
both their serialized version and checksum.

## Set explicit RNTuple read options

Use `prepare` to set the entry range and batch targets for one RNTuple field.
For an exact key cycle, find the key and pass it to `open_rntuple`.

```rust
use froot::{ReadOptions, RootFile};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rntuple_discovery/mixed-raw.root");
let file = RootFile::open(path, ReadOptions::with_budget(32_768)?)?;
let ntuple = file.rntuple("events")?;
let field = ntuple.schema().field_named(b"event")?.ok_or("missing event")?;
let mut reader = ntuple.prepare(&field)?.reader(0..ntuple.entries(), 32, 128)?;
while let Some(batch) = reader.try_next_batch()? {
    println!("{:?}", batch.column(&field)?.as_i32()?);
#   assert_eq!(batch.column(&field)?.as_i32()?, &[42, 99]);
}
# Ok(())
# }
```

The [RNTuple reference](rntuple.md) covers nested projections,
linked attributes, and streamed classes. The [mapping reference](mappings.md)
shows how to borrow typed views over a batch.
