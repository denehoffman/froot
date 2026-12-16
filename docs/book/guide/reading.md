# Reading ROOT files

If you know the dataset name, open it with `file.tree("events")?` or
`file.rntuple("events")?` and [start iterating](iteration.md).
Otherwise, list the keys in the file. Each key describes a stored object.
You can see its name, cycle and class without loading its contents.

```rust
# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/root_keys/keys.root");
let file = froot::open(path)?;
for key in file.keys() {
    let key = key?;
    let name = String::from_utf8_lossy(key.name());
    let class = String::from_utf8_lossy(key.class_name());
    println!("{name};{} ({class})", key.cycle());
}
# Ok(())
# }
```

## Open a directory

Each call to `directory` opens one level. A slash or semicolon in a name is
literal. Once inside, use the same `keys`, `tree`, `rntuple`, `object` and
`record` methods you would use at the file root.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/root_keys/directories.root");
let file = froot::open(path)?;
let nested = file.directory("nested")?;
let key = nested.key_exact(b"same", 1)?.ok_or("missing key cycle")?;
println!("{}", String::from_utf8_lossy(key.title()));
# assert_eq!(key.title(), b"nested value");
# Ok(())
# }
```

## Read a named object

A file can contain several versions of the same object, called *cycles*.
`object` reads the latest cycle. To compare it with the first one, look up
cycle 1 with `key_exact` and pass the key to `object_at`. The lookup uses
the key name, which can differ from the histogram's own name.

```rust
use froot::TH1D;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/histogram/histograms.root");
let file = froot::open(path)?;
let plots = file.directory("plots")?;
let pt = plots.object::<TH1D>("pt")?;
# assert_eq!(pt.name(), b"intrinsic");
# assert_eq!(pt.bins(), &[2.25, 3.0, 5.0]);
let key = plots.key_exact(b"pt", 1)?.ok_or("missing cycle 1")?;
let first_cycle = plots.object_at::<TH1D>(&key)?;
println!("first {:?}, latest {:?}", first_cycle.bins(), pt.bins());
# assert_eq!(first_cycle.bins(), pt.bins());
# Ok(())
# }
```

Use `TObjString` for text, `TNamed` for a name and title, or
`TParameter<f64>` for a stored `TParameter<double>`. See
[histograms, profiles and graphs](histograms.md) for bin contents and
uncertainties, or the [named object reference](../reference/objects.md)
for the supported class versions.

## Read members of a C++ object

A record lets you inspect a stored object without defining a Rust struct.
Here `RunEvent` appears both as a standalone key and as a branch in
`events`. The same path reads the `x` coordinate from either one.

```rust
# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/conventional_records/records.root");
let file = froot::open(path)?;
let event = file.record("record")?;
let x = event.get::<f64>(["point", "x"])?;
# assert_eq!(x, 3.25);
let tree = file.tree("events")?;
for row in tree.rows()? {
    let row = row?;
    let event = row.record("record")?;
    let energy = event.get::<f64>("energy")?;
    let x = event.get::<f64>(["point", "x"])?;
    println!("{x} {energy}");
}
# Ok(())
# }
```

Each name is literal. `"point.x"` looks for one member containing a dot.
Use `["point", "x"]` for two levels. The Rust type must match the stored
type. See [class dictionaries and custom streamers](../reference/objects.md#classes-described-by-streamerinfo)
for the layouts froot can read automatically.

## Inspect a TTree before reading it

`tree.branches()` lists physical branches in file order. Follow
`children()` to inspect subbranches. This list includes branches that froot
can identify but cannot decode. Use `tree.schema()` to find the fields
you can [select](iteration.md#select-several-branches).
