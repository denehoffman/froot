# Named objects, class codecs, and TTree metadata

## Typed named objects

Use the same type with `object::<T>`, `object_at::<T>` and `write_object`.
Both `froot` and `froot::objects` export the ROOT names. The earlier
`Th1D` spelling remains an alias for `TH1D`.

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
cover all 15 `C`, `S`, `I`, `F` and `D` classes in ROOT 5.34.38, 6.08.06,
6.12.06, 6.16.00 and 6.24.04. The 6.24.04 tests include both uncompressed
and zlib files. ROOT 6.32.20 and 6.40.04 also cover the three `L` classes.
Enable `zlib` to read the compressed class dictionaries in the three
oldest fixtures. The default features include it.

Copying writes the current layout even when the input uses an earlier one.
Output uses `TH1` v8, `TAxis` v10 and, where applicable, `TH2` v5 or `TH3`
v6. The concrete classes use v3 for one axis and v4 for two or three axes.
The `L` classes use v0 in every dimension.

Older histograms without a per-object overflow policy inherit ROOT's global
setting. Copying preserves uniform or variable axes, titles, statistics,
drawing properties, flow cells and bin labels. Use `x_label(i)` or
`x_labels()` for zero-based regular bins, with the same methods for Y and Z.
Labels can be sparse. ROOT stores a bin number with each label, so their
order in the file need not match bin order. Histogram fill buffers, custom
label display overrides and attached functions return `ErrorKind::Unsupported`.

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
Graph function lists must be empty or absent.

## Read standalone objects

A [typed object](#typed-named-objects) such as `TH1D` has a dedicated
Rust API. To inspect a class as a record, look up its key, prepare the
decoder and load the values. Here the `p4` key holds a `TLorentzVector` v4.
Its `fP` member holds a `TVector3` v3.

```rust
use froot::DecoderRegistry;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/physics/physics.root");
let file = froot::open(path)?;
let keys = file.key_catalog();
let key = keys.key_latest(b"p4")?.ok_or("missing p4")?;
let plan = file.prepare_object(&key, &DecoderRegistry::standard())?;
# assert_eq!(plan.source_class().version(), 4);
# assert_eq!(plan.source_class().checksum(), Some(0xe3dec1a1));
let value = file.load_object(&plan)?;
# drop(plan);
# drop(file);
let record = value.record();
let energy = record.field_named(b"fE")?.ok_or("missing energy")?;
let momentum = record.field_named(b"fP")?.ok_or("missing momentum")?;
let p = record.record(&momentum)?;
let x = p.field_named(b"fX")?.ok_or("missing X component")?;
println!("E = {}, px = {}", record.f64(&energy)?, p.f64(&x)?);
# assert_eq!(record.f64(&energy)?, 10.5);
# assert_eq!(p.f64(&x)?, 1.25);
# Ok(())
# }
```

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
let event = value.record();
let field = event.field_named(b"point")?.ok_or("missing point")?;
let point = event.record(&field)?;
let x = point.field_named(b"x")?.ok_or("missing x")?;
println!("x = {}", point.f64(&x)?);
# assert_eq!(point.f64(&x)?, 3.25);
# Ok(())
# }
```

The conventional decoder handles up to 64 direct members per class. It
recognizes `int`, `unsigned int`, `double`, supported primitive vectors,
persisted bases and embedded records with an unambiguous catalog version.
It checks versions again when reading the data. Recognizing a declaration
in the catalog alone doesn't guarantee a decoder for its bytes.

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

`TClonesArray` version 4 loads through the same standalone object and unsplit
TTree entry points for dense and sparse objectwise arrays and dense memberwise
bypass arrays. Its logical record contains a `TObject`
base, byte-preserving `name`, signed `lower_bound`, and general `elements`
Sequence of Optional records. Serialized order, holes and explicitly declared
trailing empty slots are preserved; allocation
capacity is not a logical field. Array status bits and element source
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

Physics writing uses an independent `EncoderRegistry`, with exact declared
TLorentzVector 4, TVector3 3 and TObject 1 targets. Decoder registrations confer
no write capability. Each prepared encoder exposes its logical input schema,
class/version/checksum, base/member child targets, transport capabilities and
maximum encoded capacity. The delivered writer transport is objectwise;
memberwise and split requests fail before output bootstrap.

```rust
use froot::{DecoderRegistry, EncodeTarget, EncoderRegistry, FileWriter,
    ReadOptions, RootFile, WriteOptions};
use froot::io::MemorySource;
use std::io::Cursor;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let input = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/physics/physics.root"));
let source = RootFile::from_source(MemorySource::new(input.as_slice()), ReadOptions::with_budget(200_000)?)?;
let keys = source.key_catalog();
let read = source.prepare_object(&keys.key_latest(b"p4")?.unwrap(), &DecoderRegistry::standard())?;
let value = source.load_object(&read)?;
let mut writer = FileWriter::new_object(Cursor::new(Vec::new()), b"momentum",
    EncodeTarget::objectwise(b"TLorentzVector", 4), &EncoderRegistry::standard(),
    WriteOptions::new(200_000, 7)?).map_err(|failure| failure.error)?;
writer.write_object(value.record())?;
let output = writer.finish().map_err(|failure| failure.error)?;
assert_eq!(output.entries, 1);
# Ok(())
# }
```

`new_record_tree(destination, tree, field, target, registry, options)` declares
one unsplit object field. `append_records` takes compatible `RecordColumns`
from retained batches; it encodes values explicitly rather than treating Rust
struct memory as a ROOT layout. Input schema mismatch and admission refusal are
recoverable preflight errors. Once encoding starts, a codec or destination error
makes the writer terminal `Failed`, preserving accepted-entry progress and
returning the original destination through finish/abort. A standalone target
accepts exactly one `write_object` call; an empty declared TTree is valid.

External `EncoderFactory`/`EncoderPlan` implementations can independently
replace admitted class encoders, including sequential implementations. Factory
preparation declares framing, required input schema, capacities and exact child
plans. Missing/conflicting children and foreign owner schemas fail before format
writes. `EncodeContext` bounds output, encodes declared children and admits
workspace under the writer's shared budget; retained plans freeze registration
choices. Encoder errors retain target class/version, stage, current accounting
and available event coordinates. Custom plans remain responsible for their wire
contract and any additional allocations.

Caller-owned registries can register an external class dictionary with
`EncoderRegistry::register_declared` and can mark a decoder family as requiring
exact registrations with `DecoderRegistry::require_registration`. The encoder
accepts static declarations for scalar members, bases and embedded objects with
explicit child versions. Prepared plans retain those declarations or the source
catalog under the file owner's budget. The
[external consumer](../../../tests/fixtures/custom_streamers/README.md) writes and reads a
handwritten class whose two versions share a checksum but use different field
orders. Each direction uses checked child dispatch and declares workspace
through the context. Public codec traits support sequential `Rc` state.

For [conventional records](#classes-described-by-streamerinfo), use
`EncoderRegistry::register_conventional` with the target class declarations
and exact versions of embedded children. The writer resolves children before
writing the file, then writes bases and members in declaration order. Each
class can have up to two direct child plans, including bases. The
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
