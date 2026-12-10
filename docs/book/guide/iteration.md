# Iterate over a TTree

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
