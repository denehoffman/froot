# Iterate over a TTree or RNTuple

## TTree branches

Open a local ROOT file with `froot::open` and get a TTree by its stored
name. Each row reports its original entry number. The exact Rust scalar type
must match the branch type.

```rust
# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_projection/events.root");
let file = froot::open(path)?;
let tree = file.tree("events")?;
for row in tree.rows()? {
    let row = row?;
    println!("{}: {}", row.entry(), row.get::<f64>("y")?);
}
# Ok(())
# }
```

To read only one scalar branch, iterate over the branch directly or borrow
a slice from each batch. Ordinary strings and raw byte names work in either
case. Name punctuation is matched literally.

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

Select the branches needed for an operation. Each batch aligns them by their
original entry numbers, even when the branches use different basket boundaries.
A selection can also be read with `rows()`. For structural branches, use
`row.record(name)` or `batch.branch_column(name)` to inspect the checked
record or array.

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

Rows retain their decoded batch. Release each row and batch when you have
finished with it to make its memory available for later reads. Use
`RootFile::open(path, options)` or an explicit projection reader for control
over owner limits, entry ranges, and batch targets.

## RNTuple fields

Open an RNTuple by name and select fields in the order you want to read
them. A single scalar field can yield individual values or typed batches.
Batch coordinates always refer to the original entries.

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

Use `ntuple.rows()` to iterate over all fields, or `selected.rows()` to
read only the projection. The same `row.get::<T>(name)` and `row.entry()`
methods work with both dataset formats.

## Keep selected TTree entries

Pass the input schema to the output file to declare a tree. A normal Rust
loop can apply several cuts, calculate derived values, and track counts
before appending an accepted row. Append order determines the entry order
in the output file.

```rust,no_run
# fn main() -> Result<(), Box<dyn std::error::Error>> {
let input = froot::open("run.root")?;
let source = input.tree("events")?;
let mut output = froot::create("skim.root")?;
let mut skim = output.create_tree("events", source.schema())?;
for row in source.rows()? {
    let row = row?;
    if row.get::<f64>("energy")? > 10.0 {
        skim.append(&row)?;
    }
}
output.finish()?;
# Ok(())
# }
```

A skim supports primitive scalars, fixed-size primitive arrays, and
counted primitive arrays with their stored counters. An unsupported
branch produces a setup error with the branch name. An incomplete row
cannot fill a declared tree. You can finish a file with zero accepted
rows and reopen the tree with its declared branches. The default file
writer protects an existing destination, and publication happens in
`output.finish()`.

## Keep selected RNTuple entries

Use `input.rntuple(name)` and `output.create_rntuple(name, source.schema())`
with the same selection loop. The writer derives native fields, fixed
arrays, records, collections, strings, optionals, and variants when their
shapes have a supported writable layout.

```rust,no_run
# fn main() -> Result<(), Box<dyn std::error::Error>> {
let input = froot::open("run.root")?;
let source = input.rntuple("hits")?;
let mut output = froot::create("skim.root")?;
let mut skim = output.create_rntuple("hits", source.schema())?;
for row in source.rows()? {
    let row = row?;
    if row.get::<i32>("event")? > 10 {
        skim.append(&row)?;
    }
}
output.finish()?;
# Ok(())
# }
```

The declared schema covers main entries. Linked attributes have their own
entry ranges and require explicit remapping for a filtered dataset.

## Select a directory

Use `directory(name)` to open an existing child. The handle has the same
`keys()`, `tree(name)`, and `rntuple(name)` operations as the file root.
Each name is literal, so navigate one level at a time.

```rust,no_run
# fn main() -> Result<(), Box<dyn std::error::Error>> {
let input = froot::open("run.root")?;
let events = input.directory("analysis")?.directory("runs")?.tree("events")?;

let mut output = froot::create("skim.root")?;
output.create_directory("analysis")?.create_directory("runs")?;
let mut skim = output.directory("analysis")?.directory("runs")?
    .create_tree("events", events.schema())?;
for row in events.rows()? {
    skim.append(&row?)?;
}
output.finish()?;
# Ok(())
# }
```

On an open output file, `create_directory` declares a child and `directory`
revisits one. A writable directory and any dataset writer borrowed from it
use the same open file. When making several declarations through a named
directory handle, use `handle.reborrow()` to keep the handle available for
the next operation.

## Read and write a named object

Use `keys()` to inspect stored names, classes, and cycles before decoding
an object. `object::<T>(name)` selects the latest cycle. To read a specific
cycle, take its descriptor from `key_exact` and pass it to `object_at::<T>`.

```rust,no_run
# fn main() -> Result<(), Box<dyn std::error::Error>> {
use froot::TObjString;

let input = froot::open("run.root")?;
let analysis = input.directory("analysis")?;
let label = analysis.object::<TObjString>("label")?;

let mut output = froot::create("notes.root")?;
output.create_directory("analysis")?.write_object("label_copy", &label)?;
output.write_object("status", &TObjString::new("passed"))?;
output.finish()?;
# Ok(())
# }
```

The string keeps its exact stored bytes. The output key name can differ
from both the original key name and the string contents.
