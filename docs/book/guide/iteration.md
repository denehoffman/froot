# Iterate over a TTree or RNTuple

Use rows when a decision depends on several values in one event. For a
single value per event, iterate over the branch or field directly. If your
calculation works on slices, request batches.

## Read a row

In this TTree, `x` is an `i32` and `y` is an `f64`. Print `y` only for
events with a nonnegative `x`. The entry number still refers to the input.

```rust
# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_projection/events.root");
let file = froot::open(path)?;
let tree = file.tree("events")?;
for row in tree.rows()? {
    let row = row?;
    if row.get::<i32>("x")? >= 0 {
        println!("{}: {}", row.entry(), row.get::<f64>("y")?);
    }
}
# Ok(())
# }
```

`get` checks the exact stored type. Asking for an `f64` when `x` contains
an `i32` returns an error. For a record, use `row.record(name)?`.

## Read TTree fields on demand

Use `lazy_rows()` for cuts that discard many entries before you need the
expensive branches. Each `get` can read a basket and return an I/O error.
Passing a lazy row to `append` fills in the rest of the output fields.

`group` gives you one row per element of a counted array. Here `ids[n]`
and `pairs[n][2]` share a counter. Each output row has one ID and two
coordinates. Empty events produce no rows.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_counted/events.root");
# let dest = std::env::temp_dir().join(format!("froot-book-lazy-{}.root", std::process::id()));
let file = froot::open(path)?;
let tree = file.tree("events")?;
let hits = tree.group("n")?.entry("event")?.index("hit")?;

let mut output = froot::create(&dest)?;
let mut skim = output.create_tree("hits", hits.schema())?;
for hit in hits.lazy_rows()? {
    let hit = hit?;
    if hit.get::<i32>("ids")? % 2 == 0 {
        skim.append(&hit)?;
    }
}
output.finish()?;
# assert!(froot::open(&dest)?.tree("hits")?.entries() > 0);
# std::fs::remove_file(dest)?;
# Ok(())
# }
```

Use the same view inside an event loop when you need to compare hits
or make one decision per event.

```rust
# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_counted/events.root");
# let file = froot::open(path)?;
# let tree = file.tree("events")?;
# let hits = tree.group("n")?.entry("event")?.index("hit")?;
for event in tree.lazy_rows()? {
    let event = event?;
    let mut accepted = 0;
    for hit in event.group(&hits)? {
        if hit.get::<i32>("ids")? % 2 == 0 {
            accepted += 1;
        }
    }
    println!("event {} has {accepted} accepted hits", event.entry());
}
# Ok(())
# }
```

The original positions survive filtering. See [lazy tree views](../reference/read-plans.md#lazy-tree-views)
for indexed collections, repeated fields and object reads.

## Read one TTree branch

These loops are alternatives. Each starts a new scan of `x`. Use ordinary
strings for names, or a byte slice if the stored name isn't UTF-8.

```rust
# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_projection/events.root");
# let file = froot::open(path)?;
# let tree = file.tree("events")?;
for value in tree.branch::<i32>("x")? {
    println!("{}", value?);
}

for batch in tree.branch::<i32>("x")?.batches()? {
    let batch = batch?;
    println!("{:?}: {:?}", batch.entry_range(), batch.as_slice());
}
# Ok(())
# }
```

## Select several branches

`tree.rows()` reads every branch. With a wide tree, select the branches
you need first. This also lets you skip unrelated branches that froot
can't decode. Use `selected.rows()?` for the loop above or take slices
from `selected.batches()?`. The slices line up by entry even when ROOT
split the branches into baskets at different places.

```rust
# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_projection/events.root");
# let file = froot::open(path)?;
# let tree = file.tree("events")?;
let selected = tree.select(["x", "y"])?;
for batch in selected.batches()? {
    let batch = batch?;
    let xs = batch.branch::<i32>("x")?;
    let ys = batch.branch::<f64>("y")?;
    for (x, y) in xs.iter().zip(ys) {
        println!("{x} {y}");
    }
}
# Ok(())
# }
```

Use `batch.branch_column(name)?` to inspect an array or record.

## Apply a cut before reading a TTree object

Suppose `x` is cheap to read and `p4` is a four-vector. Read `x` first
and save the entry numbers that pass your cut. Then ask for `p4` only
on those entries.

```rust
# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_projection/events.root");
# let file = froot::open(path)?;
# let tree = file.tree("events")?;
let mut keep = Vec::new();
for row in tree.select(["x"])?.rows()? {
    let row = row?;
    if row.get::<i32>("x")? > 5000 {
        keep.push(row.entry());
    }
}

for row in tree.select(["p4"])?.rows_for(&keep)? {
    let row = row?;
    let energy = row.record("p4")?.get::<f64>("fE")?;
    println!("{} {energy}", row.entry());
}
# Ok(())
# }
```

Keep entry numbers in increasing order, with each entry listed once.
To skim the entire tree, use `tree.rows_for(&keep)?` and append each
row to a writer created from `tree.schema()`. To apply another cut,
save the passing rows' original entry numbers for the next selection.

For slices, use [`batches_for`](../reference/read-plans.md#read-a-list-of-ttree-entries).
Each batch has an `entries()` slice that lines up with the selected values.

## RNTuple fields

RNTuples use `field` where TTrees use `branch`. As before, choose either
individual values or a slice at a time.

```rust
# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rntuple_discovery/mixed-raw.root");
let file = froot::open(path)?;
let ntuple = file.rntuple("events")?;
for event in ntuple.field::<i32>("event")? {
    println!("{}", event?);
}

for batch in ntuple.field::<i32>("event")?.batches()? {
    println!("{:?}", batch?.as_slice());
}
# Ok(())
# }
```

Here each event has a variable number of hits. The index passed to
`hits.row` is local to the batch. It starts at zero again in the next batch.

```rust
# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rntuple_discovery/mixed-raw.root");
# let file = froot::open(path)?;
# let ntuple = file.rntuple("events")?;
let selected = ntuple.select(["event", "hits"])?;
for batch in selected.batches()? {
    let batch = batch?;
    let event_ids = batch.field::<i32>("event")?;
    let hits = batch.field_column("hits")?.as_primitive_sequence()?;
    for (index, id) in event_ids.iter().enumerate() {
        println!("{id}: {} hits", hits.row(index)?.len());
    }
}
# Ok(())
# }
```

`ntuple.rows()?` and `selected.rows()?` support the same `row.get` and
`row.entry` calls as a TTree.

## Keep memory use predictable

Each row keeps its entire batch alive. To save just a few numbers, collect
the scalar values and let the row drop. For a custom entry range, batch
size or memory limit, [prepare a read plan](../reference/read-plans.md).
