# Reading ROOT files

## Find datasets and objects

Start with `froot::open(path)` for a local file. Use `file.tree("events")?`
or `file.rntuple("hits")?` when you know the stored name. Use `keys()`
to discover names, titles, classes, cycles, and record sizes before
loading a payload. [Iterate over a TTree or RNTuple](iteration.md)

```rust
# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/root_keys/keys.root");
let file = froot::open(path)?;
for key in file.keys() {
    let key = key?;
    println!("{};{} ({})", String::from_utf8_lossy(key.name()),
        key.cycle(), String::from_utf8_lossy(key.class_name()));
}
# Ok(())
# }
```

Call `directory(name)` for each level of a nested directory. A child has
the same `keys()`, `tree(name)`, and `rntuple(name)` methods as the root.
Names are literal. A slash or semicolon in a stored name is part of that
name.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/root_keys/directories.root");
let file = froot::open(path)?;
let nested = file.directory("nested")?;
let key = nested.key_exact(b"same", 1)?.ok_or("missing key cycle")?;
assert_eq!(key.title(), b"nested value");
# Ok(())
# }
```

## Read a named object

`object::<T>(name)` reads the latest key cycle for a name. For an exact
cycle, find its key with `key_exact` and pass the descriptor to
`object_at::<T>(&key)`. The key name and the payload name can differ.

```rust
use froot::TH1D;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/histogram/histograms.root");
let file = froot::open(path)?;
let plots = file.directory("plots")?;
let pt = plots.object::<TH1D>("pt")?;
assert_eq!(pt.name(), b"intrinsic");
assert_eq!(pt.bins(), &[2.25, 3.0, 5.0]);
let key = plots.key_exact(b"pt", 1)?.ok_or("missing cycle 1")?;
let first_cycle = plots.object_at::<TH1D>(&key)?;
assert_eq!(first_cycle.bins(), pt.bins());
# Ok(())
# }
```

Use the class name from the key for a histogram. For example, `TH2F`
stores two axes and `f32` contents. `shape()` lists the number of regular
bins in X, Y, Z order. `bin` uses zero-based coordinates. `bin_with_flow`
uses ROOT bin numbers, with 0 for underflow and N + 1 for overflow on
each axis.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/histogram/histograms.root");
# let file = froot::open(path)?;
let plane = file.directory("plots")?.object::<froot::TH2F>("TH2F")?;
assert_eq!(plane.shape(), [2, 3]);
assert_eq!(plane.bin([1, 1]), Some(4.0));
assert_eq!(plane.bin_with_flow([0, 1]), Some(-3.0));
# Ok(())
# }
```

Labeled axes, profiles and graphs use the same object lookup. Label indices
start at zero. A missing label returns `None`. A profile bin gives the
weighted mean, and `bin_stats` also gives its error and weight information.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
use froot::{TH3I, TProfile, TGraphErrors};

# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/plots/plots624.root");
let file = froot::open(path)?;
let cuts = file.object::<TH3I>("cuts")?;
assert_eq!(cuts.x_label(2), Some("selected".as_bytes()));

let response = file.object::<TProfile>("line")?;
let bin = response.bin_stats([1]).unwrap();
assert_eq!(bin.mean, 3.);
assert_eq!(bin.entries, 3.);

let fit = file.object::<TGraphErrors>("symmetric")?;
for ((x, y), error) in fit.points().zip(fit.y_errors()) {
    println!("{x}  {y} ± {error}");
}
# Ok(())
# }
```

Read text with `object::<TObjString>`, a name and title with
`object::<TNamed>`, and a named scalar with `object::<TParameter<f64>>`
for a ROOT `TParameter<double>`. See the [named object reference](../reference/objects.md)
for the complete type table, layouts, and decoder registries.

## Inspect physical TTree branches

`tree.branches()` lists stored branches in file order, and each descriptor's
`children()` follows the stored hierarchy. Descriptors provide the literal
name and title, branch class, object class when present, and the branch's own
entry count. This inventory also includes branches whose streams cannot be
selected. Use `tree.schema()` to plan a logical projection.

## Set explicit TTree read options

Use `RootFile::open(path, options)` to set an owner memory limit and a
prepared projection to set the entry range and batch targets. A scalar
TTree projection admits Boolean values, signed and unsigned 8-,
16-, 32- and 64-bit integers, and ordinary `f32` and `f64` leaves. It reads
actual ROOT metadata and complete baskets in Rust. Batch boundaries may cross
basket boundaries. Fixed arrays retain all dimensions, including singleton axes.
A fixed multi-leaf branch is a record whose members can also be selected
individually. A branch with one differently named leaf retains that name
as a record member. Counted primitive branches follow their stored counter
references. A projection includes the selected arrays and exposes the counter
when the caller selects it explicitly.

```rust
use froot::{ReadOptions, RootFile};
use froot::io::MemorySource;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let bytes = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_i32/events.root"));
let file = RootFile::from_source(MemorySource::new(bytes.as_slice()), ReadOptions::with_budget(32_768)?)?;
let keys = file.key_catalog();
let tree = file.open_tree(&keys.key_latest(b"events")?.unwrap())?;
let field = tree.schema().field_named(b"value.I")?.unwrap(); // Exact stored bytes.
let plan = tree.prepare(&field)?;
let mut reader = plan.reader(0..tree.entries(), 6, 24)?; // Entry range, row cap, byte target.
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

The branch's literal name is `value.I`. This example opens an in-memory
fixture with the same options you can pass to the local reader.
[Source adapters and working-memory controls](../reference/resources.md)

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

```rust,ignore
let p4 = tree.schema().field_named(b"p4")?.unwrap();
let plan = tree.prepare_members(&p4, &[&[b"fP", b"fX"], &[b"TObject", b"fUniqueID"]])?;
```

Bind dynamic handles and typed mappings against `plan.field()`. The projected
schema preserves bases, fixed dimensions, collection offsets, and sparse slot
validity. `plan.explain().branches()` lists the physical branches and any count
dependencies. `plan.explain().decodes_enclosing_object` indicates when decoding
includes the whole object. Use `tree.combine_prepared([plan, other_plan])` to
read several prepared selections together and bind against the combined schema.

The projection completes each branch in turn and keeps compact output while
reading the next. Split collections stage only the member bytes for the
requested entries, so their count and member baskets can be released in turn.
Results are published only after every selected field has been checked for
the same entries.

When a TTree basket spans batches, `rows()`, `batches()` and scalar branch
iteration can reuse its decoded bytes. Each scan can retain up to 1 MiB
of baskets and cache bookkeeping within the file's memory budget. This
avoids fetching and decompressing the same basket for each batch.

For explicit control, `PreparedProjection::reader` disables caching and
`reader_with_cache` retains recently used baskets up to a caller-specified
byte target. Under memory pressure the reader releases its cache and retries
the same entries before reducing the batch size.

Preparation resolves one exact field and validates its required index/layout.
`explain()` describes the physical branch, basket count/index capacity, and
complete-basket requirement. A schema may discover fields without a delivered
logical interpretation (`shape() == None`); selecting those fields returns
`Unsupported`. Fixed-array siblings in the admitted branch profile do not
prevent a scalar projection. Unselected and foreign handles fail
explicitly. Reopening a tree creates a distinct checked schema identity.

Batches expose exact typed native slices and checked row views over the same
storage, their original entry range, and their retained source schema identity.
They own compact decoded output and perform no later I/O. Clones share one
charge; batches survive reader/file destruction. They do not retain whole
basket buffers. Empty trees yield no batches; the final batch can be partial.

`metadata_classes()` on schemas and field handles retains the validated source
metadata class names/versions and any encountered checksum. It records storage
evidence separately from logical `Shape`: a scalar i32 does not become a
TLeafI object value. Unavailable checksums stay `None`; version-zero checksum
frames retain both their serialized version and checksum. These charged
descriptors remain inspectable after the file and tree are dropped.

## Set explicit RNTuple read options

Use `prepare` to set the entry range and batch targets for one RNTuple field.
For an exact key cycle, find the key and pass it to `open_rntuple`.

```rust
use froot::{ReadOptions, RootFile, io::MemorySource};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let bytes = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rntuple_discovery/mixed-raw.root"));
let file = RootFile::from_source(MemorySource::new(bytes.as_slice()), ReadOptions::with_budget(32_768)?)?;
let keys = file.key_catalog();
let ntuple = file.open_rntuple(&keys.key_latest(b"events")?.unwrap())?;
assert_eq!(ntuple.entries(), 2);
assert_eq!(ntuple.fields().next().unwrap().name, "event");
assert_eq!(ntuple.physical_columns()[0].bits_on_storage, 32);
let field = ntuple.schema().field_named(b"event")?.unwrap();
let mut reader = ntuple.prepare(&field)?.reader(0..ntuple.entries(), 32, 128)?;
let batch = reader.try_next_batch()?.unwrap();
assert_eq!(batch.column(&field)?.as_i32()?, &[42, 99]);
# Ok(())
# }
```

The [RNTuple reference](../reference/rntuple.md) covers nested projections,
linked attributes, and streamed classes. The [mapping reference](../reference/mappings.md)
shows how to borrow typed views over a batch.
