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
