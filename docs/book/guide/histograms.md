# Histograms, profiles and graphs

## Read bin contents

Use the class name from the key for a histogram. For example, `TH2F`
stores two axes and `f32` contents. `shape()` lists the number of regular
bins in X, Y, Z order. `bin` uses zero-based coordinates. `bin_with_flow`
uses ROOT bin numbers, with 0 for underflow and N + 1 for overflow on
each axis.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/histogram/histograms.root");
let file = froot::open(path)?;
let plane = file.directory("plots")?.object::<froot::TH2F>("TH2F")?;
assert_eq!(plane.shape(), [2, 3]);
assert_eq!(plane.bin([1, 1]), Some(4.0));
assert_eq!(plane.bin_with_flow([0, 1]), Some(-3.0));
# Ok(())
# }
```

Here `bin([1, 1])` is the second bin on each axis. `bin_with_flow([0, 1])`
is the X underflow for the first regular Y bin.

## Copy a histogram and write a new one

Read a histogram with `object::<TH1D>(name)`, or construct one from
strictly increasing bin edges and regular bin contents. Use
`from_regular_bins(min, max, bins)` to declare uniform binning.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let output_path = std::env::temp_dir().join(format!("froot-book-histogram-{}.root", std::process::id()));
# let input_path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/histogram/histograms.root");
use froot::TH1D;

let input = froot::open(input_path)?;
let histogram = input.directory("plots")?.object::<TH1D>("pt")?;
let selected = TH1D::from_bins([0.0, 1.0, 2.5], [3.0, 8.0])?
    .with_name_title("selected", "Selected events")
    .with_x_title("pT");

let mut output = froot::create(&output_path)?;
let mut plots = output.create_directory("plots")?;
plots.write_object("pt", &histogram)?;
plots.write_object("selected", &selected)?;
output.finish()?;
# let copy = froot::open(&output_path)?;
# assert_eq!(copy.directory("plots")?.object::<TH1D>("pt")?.bins(), histogram.bins());
# drop(copy);
# std::fs::remove_file(output_path)?;
# Ok(())
# }
```

`bins()` returns the regular bins. `with_flow_bins()` includes underflow
first and overflow last. `sumw2()` returns stored squared errors in that
same order when ROOT wrote an explicit error array. Newly constructed
values start with zero flow bins and can supply them with `with_flows`.
Use `with_sumw2` to add a complete squared-error array.
Construction from bin contents starts with zero entries and fill statistics.
Reading and copying an existing histogram preserves its stored statistics.

### Two and three dimensions

Give `from_bins` one edge array per axis followed by the regular bin
contents. X varies fastest, then Y, then Z. For uniform bins, pass a
`(count, min, max)` tuple per axis to `from_regular_bins`.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
use froot::{TH2F, TH3I};

let plane = TH2F::from_bins([0., 1., 3.], [-1., 0., 1.], [1., 2., 3., 4.])?
    .with_x_title("energy")
    .with_y_title("angle");
assert_eq!(plane.bin([0, 1]), Some(3.));
let volume = TH3I::from_regular_bins(
    (2, 0., 2.), (1, -1., 1.), (3, 0., 3.), [1, 2, 3, 4, 5, 6],
)?;
assert_eq!(volume.bin([0, 0, 2]), Some(5));
# Ok(())
# }
```

Write either value with `write_object`. In two and three dimensions,
`bins()` iterates over regular contents, skipping the flow cells that
surround each row and plane. `with_flow_bins()` and `sumw2()` use the
full ROOT cell order, including the flow cells on every axis.
[Supported classes and layouts](../reference/objects.md#typed-named-objects)

## Inspect labels, profiles and error bars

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
let bin = response.bin_stats([1]).ok_or("missing second bin")?;
println!("mean = {}, entries = {}", bin.mean, bin.entries);
# assert_eq!(bin.mean, 3.);
# assert_eq!(bin.entries, 3.);

let fit = file.object::<TGraphErrors>("symmetric")?;
for ((x, y), error) in fit.points().zip(fit.y_errors()) {
    println!("{x}  {y} ± {error}");
}
# Ok(())
# }
```

## Write a cut flow, a response profile and a graph

Use one label per regular bin. An empty string leaves that bin unlabeled.
For a profile, specify the edges and fill individual measurements.
`TGraphErrors::new` takes X, Y, X error and Y error arrays in point order.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
use froot::{TH1I, TProfile, TGraphErrors};

let cuts = TH1I::from_regular_bins(0., 3., [100, 75, 42])?
    .with_x_labels(["all", "trigger", "selected"])?;

let mut response = TProfile::new([0., 1., 3.])?;
response.fill(0.5, 4.)?;
response.fill_weighted(0.5, 7., 2.)?;
assert_eq!(response.bin([0]), Some(6.));

let graph = TGraphErrors::new([1., 2.], [3., 5.], [0., 0.], [0.2, 0.3])?;
let path = "plots.root";
# let dir = std::env::temp_dir().join(format!("froot-book-{}-{path}", std::process::id()));
# let path = dir.as_path();
let mut file = froot::create(path)?;
let mut plots = file.create_directory("plots")?;
plots.write_object("cutflow", &cuts)?;
plots.write_object("response", &response)?;
plots.write_object("data", &graph)?;
file.finish()?;
# std::fs::remove_file(path)?;
# Ok(())
# }
```

The same `write_object` call copies a value read from another file.
See [profiles and graphs](../reference/objects.md#profiles-and-graphs)
for the other dimensions, uncertainty arrays, and supported ROOT versions.
