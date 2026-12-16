# Named objects, class codecs, and TTree metadata

## Typed named objects

Use the same type with `object::<T>`, `object_at::<T>` and `write_object`.
Both `froot` and `froot::objects` export the ROOT names.

| Native bin type | One axis | Two axes | Three axes |
| --- | --- | --- | --- |
| `i8` | `TH1C` | `TH2C` | `TH3C` |
| `i16` | `TH1S` | `TH2S` | `TH3S` |
| `i32` | `TH1I` | `TH2I` | `TH3I` |
| `i64` | `TH1L` | `TH2L` | `TH3L` |
| `f32` | `TH1F` | `TH2F` | `TH3F` |
| `f64` | `TH1D` | `TH2D` | `TH3D` |

The requested histogram class must match the key. Contents retain their
native precision. Edges, statistics, and stored squared errors use `f64`.
The reader checks the class and base dictionaries against the serialized
frames. The [historical fixtures](../../../tests/fixtures/histogram/README.md#historical-releases)
cover `C`, `S`, `F` and `D` in ROOT 3.05.05, add `I` from 4.04.02
and include `L` in 6.32.20 and 6.40.04. The oldest `TH3` base (v3)
omits seven Y and Z statistics. froot fills these with zeros, as ROOT
does when reading into the current class. Enable the default `zlib`
feature for older `CS` and `ZL` dictionaries. Some producers compressed
the dictionary even when the histograms themselves were uncompressed.

Copying writes the current layout even when the input uses an earlier one.
Output uses `TH1` v8, `TAxis` v10 and, where applicable, `TH2` v5 or `TH3`
v6. The concrete classes use v3 for one axis and v4 for two or three axes.
The `L` classes use v0 in every dimension.

Older histograms without a per-object overflow policy inherit ROOT's global
setting. Copying preserves uniform or variable axes, titles, statistics,
drawing properties, flow cells and bin labels. Use `x_label(i)` or
`x_labels()` for zero-based regular bins, with the same methods for Y and Z.
Labels can be sparse. ROOT stores a bin number with each label, so their
order in the file need not match bin order. `histogram.functions()` returns
the attached list, including drawing options. Unsupported member classes,
histogram fill buffers and custom label display overrides return
`ErrorKind::Unsupported`.

Geant4 histograms can use a different transport. froot checks the stored
dictionary chain before reading the bare version headers on the `TH1` v3
and `TH2` v3 layouts with `TAxis` v6. The [upstream sample checks](../../../tests/fixtures/native_objects/README.md)
cover `TH1D` and `TH2D` in this format.

| ROOT metadata class | Rust type | Accessors |
| --- | --- | --- |
| `TObjString` | `TObjString` | `as_bytes()`, `as_str()` |
| `TNamed` | `TNamed` | `name()`, `title()` |
| `TParameter<bool>` | `TParameter<bool>` | `name()`, `value()` |
| `TParameter<int>` | `TParameter<i32>` | `name()`, `value()` |
| `TParameter<Long64_t>`, `TParameter<long>` | `TParameter<i64>` | `name()`, `value()` |
| `TParameter<float>` | `TParameter<f32>` | `name()`, `value()` |
| `TParameter<double>` | `TParameter<f64>` | `name()`, `value()` |

New `i64` parameters use `Long64_t`. Reading a 32-bit `long` widens the
value to `i64`. Writing the loaded object preserves the source declaration,
unique ID and persistent status bits. Construct a new parameter with
`TParameter::new(name, value)` to choose a different type.

## Profiles and graphs

[Native ROOT 6.24.04 and 6.40.04 fixtures](../../../tests/fixtures/plots/README.md)
cover all six classes below. Each type supports `object` and `write_object`.

| Type | Construction | Stored class version |
| --- | --- | --- |
| `TProfile` | `new(x_edges)` | 7 |
| `TProfile2D` | `new(x_edges, y_edges)` | 8 |
| `TProfile3D` | `new(x_edges, y_edges, z_edges)` | 8 |
| `TGraph` | `new(x, y)` | 4 or 5 |
| `TGraphErrors` | `new(x, y, ex, ey)` | 3 |
| `TGraphAsymmErrors` | `new(x, y, ex_low, ex_high, ey_low, ey_high)` | 3 |

For a uniform profile, pass one `(count, min, max)` tuple per axis to
`from_regular_bins`. Call `fill` with the coordinates and measured value.
`fill_weighted` takes the weight last. A measurement outside stored value
limits returns `Ok(false)`. Coordinates outside the axes fill flow bins.

`entries()` counts fills. Each `ProfileBin` contains the mean, error, sum of
weights (`entries`) and effective entry count. With stored squared weights
this count is the square of the total weight divided by the sum of squared
weights. `bin_stats` uses zero-based regular coordinates and
`bin_stats_with_flow` uses ROOT bin numbers. The default error is the
standard error on the mean. `with_error_mode` selects `ProfileError::Mean`,
`Spread`, `Integer` or `Gaussian`, following the
[ROOT profile error modes](https://root.cern.ch/doc/v640/classTProfile.html).
Copying retains both the per-bin sums and the global moments.

Graphs preserve duplicate coordinates and point order. `x()` and `y()`
borrow the coordinate arrays. `points()` yields pairs. Symmetric errors
use `x_errors()` and `y_errors()`. For asymmetric errors use
`x_errors_low()`, `x_errors_high()` and the corresponding Y methods.
`axis_histogram()` returns the optional `TH1F` that ROOT saved for drawing.
Output uses `TGraph` v5, including inside the two error graph classes.
Use `graph.functions()` to inspect an optional list of fits and annotations.
Both histograms and graphs accept a `TList` through `with_functions`.

## Vectors, matrices and collections

`object::<T>` reads the complete value. `record` is useful when you want
one member or need to work with a class described by its dictionary.

```rust
use froot::{CollectionValue, TList, TLorentzVector};

# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/native_objects/native.root");
let file = froot::open(path)?;
let p = file.object::<TLorentzVector>("TLorentzVector")?;
println!("px = {}, E = {}", p.momentum.x, p.energy);
let list = file.object::<TList>("TList")?;
for (item, option) in list.entries() {
    if let Some(CollectionValue::TObjString { value, .. }) = item {
        println!("{} with option {:?}", value.as_str()?, option);
    }
}
# Ok(())
# }
```

Use `write_object` to write a loaded object or a newly constructed value.
For example, `out.write_object("beam", &TLorentzVector::new(0., 0., 8., 8.))?`
stores a four-vector under the key `beam`.

| Class | Stored layout and access |
| --- | --- |
| `TVector2`, `TVector3`, `TLorentzVector` | Typed vectors read v1–3 and write v3. The four-vector uses v4 with an embedded `TVector3`. |
| `TArrayC`, `TArrayS`, `TArrayI`, `TArrayL`, `TArrayL64`, `TArrayF`, `TArrayD` | `as_slice()` borrows native elements. `TArrayL` uses 64-bit words. |
| `TVectorF`, `TVectorD`, `TMatrixF`, `TMatrixD` | `values()` borrows the stored order. Matrix rows are contiguous. Lower bounds are retained separately. |
| `TMatrixFSym`, `TMatrixDSym` | `values()` holds the packed upper triangle. `get(row, col)` uses zero-based coordinates on either side of the diagonal. |
| `TBits`, `TString`, `TDatime`, `TTime`, `TUUID` | Indexed bits, byte strings, calendar components, milliseconds and UUID bytes. |
| `TList`, `THashList`, `TObjArray`, `TMap` | Lists read v4–5, arrays and maps v1–3. Lists retain link options. Arrays preserve holes and lower bounds. |

Collections can refer to earlier members of the same key, including members
of sibling collections. froot rewrites these references when the output key
changes. Cycles and reference chains deeper than 16 levels are unsupported.
`THashTable` exposes entries in storage order. `TRef`, `TRefArray`, `TRefTable`,
`TProcessID` and `TProcessUUID` expose stored identifiers.
Copying an identifier does not remap the target into another file.

`TChain::files()` returns the stored tree names and paths in a v5 manifest.
`offsets()` gives the corresponding entry boundaries. Reading the manifest
never opens a referenced file. `TBranchRef` support is limited to standalone
metadata with no external baskets.

## Fits and drawing objects

```rust
use froot::RooFitResult;

# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/native_objects/native.root");
let file = froot::open(path)?;
let fit = file.object::<RooFitResult>("RooFitResult")?;
if let Some(mass) = fit.final_parameters().and_then(|p| p.get("m")) {
    println!("mass = {} ± {}", mass.value(), mass.error);
}
# assert_eq!(fit.covariance_matrix().unwrap().values(), &[0.0009]);
# Ok(())
# }
```

`RooFitResult` v5 includes optional parameter lists, correlation and
covariance matrices, global correlations and status history. The supported
snapshots contain `RooRealVar` v10 parameters and `RooUniformBinning` v1.
Linked expressions, alternate binnings and custom integrators are unsupported.

Read `TF1` v10–12 and `TFormula` v12–14 to inspect expressions and parameters.
Output uses v12 and v14 respectively. `TF1Parameters`, `TF1Convolution`
and `TF1NormSum` retain parameters and component functions. froot never
evaluates formulas or runs the command text in `TExec`.

`TH2Poly` v3 stores polygon bins and a spatial partition. Use `bins()` to
iterate over the bins once, even if they intersect multiple cells. Each
`TH2PolyBin` holds the content, bounds and an optional polygon object.
`overflow()` returns all nine flow counters.

`TMultiGraph`, `TGraphMultiErrors`, `TScatter` and `TEfficiency` expose their
stored data and component objects. `TCanvas` v8 and `TPad` v13 expose drawing
primitives, including `TBox`, `TText`, `TLatex`, `TPaveText` and `TPaveStats`.
A canvas containing an unsupported primitive can still fail to decode.

## STAR tables

`TTable` v4 preserves its column descriptor and fixed-width rows.
`table.schema().columns()` reports names, native types and array shapes.
`table.get(row, name, index)` returns a `ScalarValue`. Use index zero for a
scalar and a flattened index for a fixed array. `StIOEvent::table` looks up
a table by its dataset name in a STAR event with an `StEvtHddr` v3 header.
The [STAR comparison](../../../tests/fixtures/native_objects/README.md) checks
shared descriptors, header fields and row bytes with uproot.

## Read standalone objects

A [typed object](#typed-named-objects) such as `TH1D` has a dedicated
Rust API. Use `record` to inspect individual members of a stored class.
Here `p4` holds a `TLorentzVector` v4. Its `fP` member holds a `TVector3` v3.

```rust
# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/physics/physics.root");
let file = froot::open(path)?;
let p4 = file.record("p4")?;
# assert_eq!(p4.source_class().version(), 4);
# assert_eq!(p4.source_class().checksum(), Some(0xe3dec1a1));
# drop(file);
let energy = p4.get::<f64>("fE")?;
let px = p4.get::<f64>(["fP", "fX"])?;
println!("E = {energy}, px = {px}");
# assert_eq!(energy, 10.5);
# assert_eq!(px, 1.25);
# Ok(())
# }
```

`record` reads the latest key cycle. Pass a key to `record_at` to choose
the cycle, or a name and a decoder registry to `record_with_registry` to
control class interpretation. All three work in a directory too.

`SourceCatalog` describes the stored classes, versions, checksums and member
declarations. `Schema` describes the decoded fields. Bases such as `TObject`
stay separate records with their own `fUniqueID` and `fBits`. Look up each
member in its enclosing record or use `FieldHandle::children` to inspect
the hierarchy. Handles belong to a specific schema and record.

A loaded record owns its values and metadata. You can close the file and
keep reading the record without further I/O. A `ValueMapping` can borrow
from the record even after its binding is dropped. See the
[physics fixtures](../../../tests/fixtures/physics/README.md) for the
dictionary and framing used in this example.

### Classes described by StreamerInfo

The standard registry tries an exact decoder first. For an unfamiliar
class it can build a decoder from StreamerInfo when every member has a
supported conventional layout. The [example class](../../../tests/fixtures/conventional_records/README.md)
`RunEvent` inherits `RunBase` and contains a `HitPoint`. All three use
the generic decoder.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/conventional_records/records.root");
# let file = froot::open(path)?;
# let keys = file.key_catalog();
use froot::{DecoderInterpretation, DecoderRegistry};

let key = keys.key_latest(b"record")?.ok_or("missing record")?;
let plan = file.prepare_object(&key, &DecoderRegistry::standard())?;
assert_eq!(plan.interpretation(), DecoderInterpretation::Conventional);

let value = file.load_object(&plan)?;
let x = value.get::<f64>(["point", "x"])?;
println!("x = {x}");
# assert_eq!(x, 3.25);
# Ok(())
# }
```

The conventional decoder handles up to 64 direct members per class.
It reads booleans, signed and unsigned integers of 8, 16, 32 or 64 bits,
`float` and `double`. The type code, spelling, byte width and array shape
must agree. Use `get` for a scalar and `array` for a fixed C array, even
when the array has just one element.

```rust
# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/conventional_records/measurements.root");
let file = froot::open(path)?;
let sample = file.record("sample")?;
let bins = sample.array("bins")?;
assert_eq!(bins.dimensions(), &[2, 3]);
assert_eq!(bins.values(), froot::PrimitiveSlice::I32(&[1, 2, 3, 4, 5, 9]));
# Ok(())
# }
```

The decoder also accepts supported primitive vectors, persisted bases and
embedded records with an unambiguous catalog version. It checks the version
again in each frame. Pointer members, platform-dependent `long` and compact
floating-point types such as `Double32_t` need a separate decoder.

**Custom streamers can differ from the dictionary.** Use
`require_registration` for classes that need a custom decoder. To limit
which conventional layouts froot infers, set `MetadataPolicy::Strict` and
use `approve_conventional` for each unfamiliar class, including children.
Approval requires the class name, version and checksum. Built-in and
custom-only classes still require a matching decoder.

### Register a decoder

`DecoderRegistry::register` rejects an existing class and version unless
you specify `RegistrationPolicy::Replace`. Prepare child decoders with
`prepare_child` before loading. Later registry changes leave existing plans
intact. Each nested object and base must match its own version.

Implement `DecoderFactory` and return a `PreparedDecoder` through
`DecodeRequest::finish`. It checks the output schema's owner and reserves
space for the plan. Read bounded input and dispatch children through
`DecodeContext`. Use `Schema::record` and `RecordBuilder` to describe and
fill the result. The builder checks field names, types and completeness.
Every declared frame must be consumed before the record is returned.
If decoding fails, previously loaded records stay valid.

The file budget covers catalogs, schemas, plans, buffers and loaded values.
Reserve extra storage through the request's budget and temporary workspace
through the context. froot cannot track the registry's own storage or
allocations made independently by custom code. After a memory limit error,
release retained data or raise the limit before retrying.

`object_context()` reports the class, version, checksum, key, stage, memory
usage and any unexpected version. Diagnostic class names have a 256-byte
limit and a truncation flag. The source catalog keeps the complete names.

## Read physics objects from a TTree

For a few entries, use `row.record("p4")?`. To read the energy of every
entry as a slice, prepare the object branch once and borrow the `fE` column
from each batch.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/physics_events/events.root");
let file = froot::open(path)?;
let tree = file.tree("events")?;
let p4 = tree.schema().field_named(b"p4")?.ok_or("missing p4")?;
let plan = tree.prepare(&p4)?;
let mut reader = plan.reader(0..tree.entries(), 6, 10_000)?;
for batch in reader.batches() {
    let batch = batch?;
    let columns = batch.column(plan.field())?.as_record()?;
    let energy = columns.field_named(b"fE")?.ok_or("missing energy")?;
    let values = columns.column(&energy)?.as_f64()?;
    println!("{values:?}");
#   let first = batch.row(0)?.record(plan.field())?;
#   assert_eq!(first.f64(&energy)?, values[0]);
#   if batch.entry_range().start == 0 {
#       assert_eq!(values, &[10.5, 11.5, 12.5, 13.5, 14.5, 15.5]);
#   }
}
# Ok(())
# }
```

`prepare` uses the standard registry. Use `prepare_with_registry` for custom
decoders. Read output through `plan.field()`. The original branch handle
belongs to the discovery schema. `source_field()` and `source_class()`
preserve the original metadata. Row access, typed mappings and slices
share the decoded columns. A retained batch keeps its metadata and columns
without holding whole basket buffers or allocating one physics object per row.

The [physics event fixtures](../../../tests/fixtures/physics_events/README.md)
use unsplit `TBranchObject` v1 and `TLeafObject` v4, virtual-class prefixes
and `TBasket` v2 or v3 offset tables. The decoder checks entry boundaries,
class prefixes, byte counts and nested versions. Reference maps reset for
each entry. This layout excludes general object graphs, persistent `TRef`,
runtime substitutions of derived classes and null sentinels. The catalog
can retain pointer declarations, STL metadata and schema-evolution rules.
froot never executes those rules.

The batch byte target uses decoded row widths. Complete baskets, metadata,
columns, validation buffers and codec workspace must also fit the file
budget. Under pressure the reader can reduce the batch to one event. A
memory limit error leaves the next entry available for retry. Other errors
stop the reader without skipping entries. The error identifies the key,
branch, entry range and available class information. Failed batches leave
previously returned values intact.

## Read TTree UserInfo

`TTree::load_user_info()` explicitly loads the tree's optional ROOT `TList`.
`None` represents an absent list and an empty `UserInfo` represents a stored list
with zero entries. The snapshot retains list-level status and exposes links in
stored order, including option bytes. Use `UserInfoEntry::same_target` to check
whether two links in one snapshot point to the same object. `TNamed` and
`TObjString` targets expose their class-specific byte fields and `TObject` base
through the shared loaded-object API. Version-2 `TParameter` dictionaries for
`Bool_t`, `Float_t`, `Double_t`, `Int_t`, `Long_t`, and `Long64_t` expose `fName`,
the exact scalar `fVal`, and the persisted `TObject` base. The source dictionary
determines the logical width of `Long_t`.

Use `entry.string_map()` for a byte-counted version-1, -2, or -3 `TMap`
whose objects are strings and `entry.string_list()` for a nested version-5
`TList` of strings. Use `entry.string_list_map()` for a map of string keys to
string lists, including GlueX `DecayProductMap`. These views retain the
serialized order and any stored collection name. Version-1 maps have an empty name. Map pairs expose byte
slices for keys and values, and list entries also expose their link options.
A null object is exposed as `None`. References to admitted string objects
resolve to the same stored bytes. [ROOT TMap streamer](https://root.cern.ch/doc/v640/TMap_8cxx_source.html)

For mixed collections, start with `entry.collection()`. Each
`UserInfoValue` can expose map
pairs, list entries with options, or string bytes. The typed helpers above
return `None` if a value would be lost in that view.

```rust,no_run
# fn inspect(entry: froot::UserInfoEntry<'_>) {
if let Some(map) = entry.collection() {
    for (key, value) in map.pairs().into_iter().flatten() {
        let Some(key) = key.and_then(|key| key.string_bytes()) else { continue };
        if let Some(value) = value {
            println!("{key:?} = {:?}", value.name_bytes());
        }
    }
}
# }
```

Use `same_target()` on two values to distinguish aliases from equal strings.
Copying writes version-3 maps and version-5 lists with the original names,
null links, repeated keys, shared targets and list options. Nested values
can contain maps, lists and strings up to 16 levels including the outer
collection. Cycles, deeper nesting or other nested classes leave the
collection view unavailable. Select supported links by position to copy a
subset. Failed copies preserve previously accepted metadata.

`find_all_named()` yields matching links in stored order, including aliases.
`find_unique_named()` returns an error for duplicate names. Both operations
report incomplete lookup when a link's name is unknown. Use
`UserInfoEntry::name_bytes()` to inspect known names by position. Safely bounded
unavailable targets retain their class, location, reason, and available source
declaration. Snapshots and cloned loaded objects keep their file-owner budget
charges and can be inspected after the reader is dropped. See the
[UserInfo fixtures](../../../tests/fixtures/ttree_user_info/README.md).

## Read TClonesArray layouts

For standalone keys, `object::<TClonesArray>` reads v4 arrays of `TObjString`,
`TNamed`, `TVector2`, `TVector3` or `TLorentzVector`. `get` takes a ROOT index,
which can be negative. `slots()` starts at the lower bound and includes holes.

`write_object` preserves the storage mode of a loaded array. Dense memberwise
storage is supported for strings, three-vectors and four-vectors. Use
`TClonesArray::new(name, lower_bound, slots)` for objectwise output. The
first occupied slot supplies the class and the rest must match.

```rust
use froot::{CollectionValue, TClonesArray};

# fn main() -> Result<(), froot::Error> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/native_objects/native.root");
let file = froot::open(path)?;
let names = file.object::<TClonesArray>("columns")?;
if let Some(CollectionValue::TObjString { value, .. }) = names.get(0) {
    assert_eq!(value.as_str()?, "first");
}
# Ok(())
# }
```

For physics objects in standalone keys or unsplit tree branches, the
record API also handles dense and sparse objectwise arrays and dense
memberwise arrays. Its logical record contains a `TObject`
base, byte-preserving `name`, signed `lower_bound`, and general `elements`
Sequence of Optional records. Serialized order, holes and explicitly declared
trailing empty slots are preserved. The record omits allocation capacity. Array status bits and element source
class/version/checksum remain inspectable independently of the sequence length.

```rust
use froot::{DecoderRegistry, ReadOptions, RootFile};
use froot::io::MemorySource;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let bytes = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/clones_dense/dense.root"));
let file = RootFile::from_source(MemorySource::new(bytes.as_slice()), ReadOptions::with_budget(400_000)?)?;
let keys = file.key_catalog();
let plan = file.prepare_object(&keys.key_latest(b"p4s")?.unwrap(), &DecoderRegistry::standard())?;
let object = file.load_object(&plan)?;
let record = object.record();
let elements = record.field_named(b"elements")?.unwrap();
let values = record.sequence(&elements)?;
assert_eq!(values.len(), 4);
assert_eq!(values.source_class().unwrap().name(), b"TLorentzVector");
let item = values.optional_row(2)?.unwrap();
assert_eq!(item.f64(&item.field_named(b"fE")?.unwrap())?, 112.25);
# Ok(())
# }
```

For batches, `Column::as_sequence()` exposes offsets, shared flattened element
`RecordColumns`, and checked per-event `SequenceView` access. `as_bytes()` exposes
offsets and byte data; UTF-8 conversion is explicit. `FieldType::Sequence` in
this slice describes record elements, with primitive/record element columns;
`FieldType::SequenceOptional` constructs Sequence(Optional(Record)).
`FieldHandle::element_shape()` distinguishes Record and Optional elements.
`SequenceView::optional_row()` returns `None` for an absent slot and checks bounds.
Bulk `optional_elements()` provides `OptionalColumns` with one 0/1 validity byte
per slot and shared native child columns. Child values under a zero validity
byte are unspecified; record row access rejects those slots. Optional bulk
records require explicit handling before use as nonoptional writer input.
`RecordBuilder::sequence`, `set_bytes`, and `DecodeContext::bind_sequence` let
external codecs populate those same checked structures. Objectwise element decoding
uses independently framed child plans. `Error::element_index()` is local to the
collection and separate from dataset entry coordinates.
Builders must supply every Optional slot exactly once, as absent or as a complete
present record. `SequenceBuilder::absent` and `SequenceDecoder::absent` consume no
child bytes or reference; missing/duplicate dispositions fail before publication.
Absence is distinct from a null reference, unsupported content, and an empty
collection. Persistent references and aliases remain unsupported in this profile.

Preparation resolves the contained class from an actual serialized header,
including a complete first basket for TTree collections. No element class is
invented for an empty dataset without header evidence. Every subsequent header
must agree with the frozen contained class, version and transport. The qualified objectwise corpora cover
TLorentzVector 4 and TVector3 3, empty/dense/interior-hole/leading-hole/trailing-hole
and all-hole collections, changing lengths, non-UTF-8 names and lower bound -3.
The dense memberwise layouts for those versions read each action across all
slots. The TLorentzVector momentum action contains independently counted
TVector3 records. Both layouts use the same sequence views and retain the
array's persisted bypass bit. `ObjectPlan::transport()` and
`PreparedRead::transport()` expose the selected mode. Custom dense action layouts
use the separate exact class/version capability in `DecoderRegistry::register_memberwise`.
Sparse memberwise arrays, changed contained selectors,
nested variable element growth and reference graphs fail explicitly.
Offsets, name arenas, element columns,
metadata and old/new growth coexist under the file owner's budget, and retained
batches remain valid after reader destruction. See the
[dense collection corpus](../../../tests/fixtures/clones_dense/README.md) for provenance,
independent ROOT readback and traceable failures. The
[sparse corpus](../../../tests/fixtures/clones_sparse/README.md) verifies serialized slot
extent with fresh ROOT event state, including holes after dense events. The
[memberwise corpus](../../../tests/fixtures/clones_memberwise/README.md) verifies the
bypass flag, action grouping and embedded frames independently with ROOT.

Dense split `TClonesArray` branches for `TLorentzVector` 4 and `TVector3` 3
expose sequences of element records directly. The stored count defines the
length and order of each event's slots. Selecting an element member or group
keeps the sequence axis and the selected member's record path. The reader
fetches the count baskets and the baskets for the selected members, even when
their entry boundaries differ. `PreparedRead::explain().branches()` lists these
dependencies and `PreparedRead::transport()` reports `DecodeTransport::Split`.
The qualified layout covers dense slot data and the
persisted element members. Sparse split arrays and split output are outside
this profile. See the [split clones corpus](../../../tests/fixtures/clones_split/README.md).

## Encode physics, custom, and conventional classes

Use `EncodeTarget` to choose the class and its stored version. The
standard physics encoders write `TLorentzVector` v4, `TVector2` and `TVector3` v3 and
`TObject` v1. The registry checks each class and embedded target before
writing the header. Physics output supports objectwise streaming only.

```rust
use froot::{EncodeTarget, EncoderRegistry, FileWriter, WriteOptions};
use std::io::Cursor;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/physics/physics.root");
let file = froot::open(path)?;
let value = file.record("p4")?;
let target = EncodeTarget::objectwise(b"TLorentzVector", 4);
let mut writer = FileWriter::new_object(
    Cursor::new(Vec::new()),
    b"momentum",
    target,
    &EncoderRegistry::standard(),
    WriteOptions::new(200_000, 7)?,
).map_err(|failure| failure.error)?;
writer.write_object(value.record())?;
let output = writer.finish().map_err(|failure| failure.error)?;
assert_eq!(output.entries, 1);
# Ok(())
# }
```

Use `new_record_tree` for a single unsplit object branch. Pass
`RecordColumns` from a retained batch to `append_records`. The encoder
writes each field in ROOT order. You can retry after a schema mismatch or
a memory budget refusal during preflight. If encoding or destination I/O
fails, the writer enters `Failed`. Use `finish` or `abort` to recover the
destination and check how many entries it accepted. A standalone object
requires exactly one `write_object` call. A TTree can be empty.

Use `EncoderRegistry::register_declared` for a class with a custom streamer.
Provide a static dictionary, the version of every embedded object and a
factory that prepares an `EncoderPlan`. The factory declares the input
schema, framing, maximum output size and child encoders. `EncodeContext`
checks writes against that size. Use it to reserve temporary workspace
against the writer's memory budget.

Call `DecoderRegistry::require_registration` when reading a class that
always needs an explicit codec. The [two-version example](../../../tests/fixtures/custom_streamers/README.md)
reads and writes a class whose two versions share a checksum but store
their fields in different orders. Each version has its own registration.
Changing a registry affects only future plans.

For [conventional records](#classes-described-by-streamerinfo), use
`EncoderRegistry::register_conventional` with the target class declarations
and exact versions of embedded children. Declare a scalar with
`MemberDeclaration::scalar`. For an inline `int bins[2][3]` use
`MemberDeclaration::fixed_array(b"bins", b"", PrimitiveType::I32, &[2, 3])`.
This constructor returns `None` if the shape or size is invalid. Arrays
can have one to five positive dimensions.

The writer binds each child separately, so two members of the same class
can hold different values. Bases and embedded members count toward the
64 direct members per class. The
[conventional record fixture](../../../tests/fixtures/conventional_records/README.md)
tests standalone objects and unsplit TTree events against ROOT.

## Select split physics members

For the qualified split TLorentzVector 4 and TVector3 3 layouts, a tree schema
exposes the stored top-level field name and logical child names. Navigate
`FieldHandle::children()` through bases and embedded records, then pass a
scalar child to `tree.prepare()`. The plan's `explain().physical_branch`
identifies the single basket-bearing branch. Use `tree.prepare_members()` to
read several members together with their containing records.

Split projections retain native `f64` components and `u32` base members with
their original event coordinates. They fetch complete baskets for the selected
member. Unselected members remain unavailable in that batch, and a supported
selection can skip unrelated unsupported fields. The class, checksum, element
IDs and leaf layout identify candidate branches during discovery. Preparing
a split selection checks its ancestry against StreamerInfo without adding a
catalog dependency to ordinary scalar preparation. Requested split levels and dotted
names do not establish the layout. The
[split physics fixture](../../../tests/fixtures/physics_split/README.md) records the
actual branch hierarchy and basket indexes verified by ROOT.

The [physics output qualification](../../../tests/fixtures/physics_write/README.md)
records the tested output transport. The [writer reference](writer-options.md#combine-datasets-and-directories)
covers coordinated output and path publication.

## Encode objectwise TClonesArray

`EncoderRegistry::register_clones(element, max_slots, max_name_bytes)` qualifies
an objectwise TClonesArray 4 writer for one contained class, TLorentzVector 4
or TVector3 3. Use `EncodeTarget::objectwise(b"TClonesArray", 4)` with
`new_object` or `new_record_tree`. Both take the same collection record
schema delivered by the readers. The slot bound includes holes and trailing
empty slots. The name bound counts bytes. `PreparedEncoder::element_target()`
reports the selected class.

The writer resolves the base and contained encoders before writing the file
header. It checks collection bounds and supported value properties across
the whole append before accepting records. The owner budget covers the
maximum encoded row size, basket offsets and indexes, and class declarations.
Each occupied slot has its own object frame. A hole consumes only a presence
byte. Object references, memberwise writing, and split writing fall outside
this profile. Pinned ROOT readback verifies the bytes independently for
[standalone collections and unsplit event fields](../../../tests/fixtures/clones_write/README.md).
