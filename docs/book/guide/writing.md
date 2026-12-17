# Writing ROOT files

Choose a new path for `froot::create`. The file appears at that path when
you call `finish()`. By default, an existing file is left untouched.

## Keep selected TTree entries

A skim keeps the entries that pass your cuts. Pass the input schema to
`create_tree` once, then append whole rows. With `lazy_rows()`, the cut requests
only `y`. Appending an accepted row reads the rest of its branches.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let output_path = std::env::temp_dir().join(format!("froot-book-tree-{}.root", std::process::id()));
# let input_path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_projection/events.root");
let input = froot::open(input_path)?;
let source = input.tree("events")?;
let mut output = froot::create(&output_path)?;
let mut skim = output.create_tree("events", source.schema())?;
for row in source.lazy_rows()? {
    let row = row?;
    if row.get::<f64>("y")? > 1024.0 {
        skim.append(&row)?;
    }
}
output.finish()?;
# let copy = froot::open(&output_path)?;
# let count = copy.tree("events")?.entries();
# assert!(count > 0 && count < source.entries());
# drop(copy);
# std::fs::remove_file(output_path)?;
# Ok(())
# }
```

The output follows append order. If no entries pass, the file still
contains an empty tree with its branches. To keep just a few branches,
use `let source = input.tree("events")?.select(["x", "y"])?;` instead.
Include each array's counter before the array.

`UserInfo` is separate from the branch schema. To copy it, add this
before the loop.

```rust,no_run
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let input = froot::open("run.root")?;
# let source = input.tree("events")?;
# let mut output = froot::create("skim.root")?;
# let mut skim = output.create_tree("events", source.schema())?;
if let Some(info) = source.load_user_info()? {
    skim.copy_user_info(&info)?;
}
# Ok(())
# }
```

See [TTree skim support](../reference/writer-options.md#ttree-skims)
for object branches, custom encoders and partial `UserInfo` copies.

## Keep selected RNTuple entries

Use the same loop with `rntuple` and `create_rntuple`. Here the input
has an event ID and a variable number of hits. The hits follow their
event without a separate append.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let output_path = std::env::temp_dir().join(format!("froot-book-ntuple-{}.root", std::process::id()));
# let input_path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rntuple_discovery/mixed-raw.root");
let input = froot::open(input_path)?;
let source = input.rntuple("events")?;
let mut output = froot::create(&output_path)?;
let mut skim = output.create_rntuple("events", source.schema())?;
for row in source.rows()? {
    let row = row?;
    if row.get::<i32>("event")? > 50 {
        skim.append(&row)?;
    }
}
output.finish()?;
# assert_eq!(froot::open(&output_path)?.rntuple("events")?.entries(), 1);
# std::fs::remove_file(output_path)?;
# Ok(())
# }
```

The schema describes the main entries. [Linked attributes](../reference/rntuple.md)
have their own entry ranges. Remap them explicitly when filtering events.

## Write a TTree from scalar columns

Declare one branch per column and pass borrowed slices in declaration order.
Each append checks the slice types and lengths before accepting entries.
The declared branches are also present in empty output.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let output_path = std::env::temp_dir().join(format!("froot-book-columns-{}.root", std::process::id()));
use froot::{PrimitiveSlice, PrimitiveType};

let mut output = froot::create(&output_path)?;
let mut events = output.create_scalar_tree(
    "events",
    &[("event_id", PrimitiveType::U64), ("weight", PrimitiveType::F64)],
)?;
events.append_columns(&[
    PrimitiveSlice::U64(&[42, 43]),
    PrimitiveSlice::F64(&[1.0, -0.5]),
])?;
output.finish()?;
# assert_eq!(froot::open(&output_path)?.tree("events")?.entries(), 2);
# std::fs::remove_file(output_path)?;
# Ok(())
# }
```

For [arrays and object branches](../reference/writer-options.md#mixed-branch-inputs),
use `create_tree_from_branches`.

## Write inside a directory

Create each directory once. To add another object to a directory in the
file you're writing, call `directory` with its name. This example stores
a selection label and a scale factor alongside each other.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let output_path = std::env::temp_dir().join(format!("froot-book-directory-{}.root", std::process::id()));
use froot::{TObjString, TParameter};

let mut output = froot::create(&output_path)?;
let mut analysis = output.create_directory("analysis")?;
analysis.write_object("label", &TObjString::new("selected"))?;

let scale = TParameter::new("scale", 1.25_f64);
output.directory("analysis")?.write_object("scale", &scale)?;
output.finish()?;
# let file = froot::open(&output_path)?;
# let analysis = file.directory("analysis")?;
# analysis.object::<TObjString>("label")?;
# analysis.object::<TParameter<f64>>("scale")?;
# drop(file);
# std::fs::remove_file(output_path)?;
# Ok(())
# }
```

For nested directories, chain calls such as
`output.directory("analysis")?.directory("runs")?`. When a method consumes
the directory handle, use `handle.reborrow()` to keep using it afterward.

## Write a named object

At the file root, call `output.write_object("status", &value)?`. You can
give a copied object a new key name without changing its contents. See
[histograms, profiles and graphs](histograms.md) for an example.

## Select output compression

`froot::create` uses raw storage. To compress a new file, choose a codec
once when you open its writer. The same setting applies to named objects,
TTree baskets and RNTuple pages.

```rust,no_run
# fn main() -> Result<(), Box<dyn std::error::Error>> {
use froot::{PathWriter, WriteCompression, WriteOptions};

let options = WriteOptions::automatic(1024)?
    .with_compression(WriteCompression::Zstd { level: 5 });
let mut file = PathWriter::create("summary.root", options)?;
file.write_object("counts", &froot::TH1I::from_regular_bins(0., 2., [20, 12])?)?;
file.finish()?;
# Ok(())
# }
```

Here `1024` sets the target rows per basket. Choose a level from 1 to 9
for zlib, Zstandard or XZ. LZ4 takes no level. See
[compression settings](../reference/writer-options.md#compression-settings)
for feature flags, ROOT settings and when froot stores a block uncompressed.
