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

Load standalone `TLorentzVector` version 4 and `TVector3` version 3 objects
as retained record values through a decoder registry. This example loads
a named object from the file's root directory.

```rust
use froot::{DecoderRegistry, ReadOptions, RootFile};
use froot::io::MemorySource;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let bytes = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/physics/physics.root"));
let file = RootFile::from_source(MemorySource::new(bytes.as_slice()), ReadOptions::with_budget(100_000)?)?;
let keys = file.key_catalog();
let plan = file.prepare_object(&keys.key_latest(b"p4")?.unwrap(), &DecoderRegistry::standard())?;
assert_eq!(plan.source_class().version(), 4);
assert_eq!(plan.source_class().checksum(), Some(0xe3dec1a1));
let energy = plan.schema().field_named(b"fE")?.unwrap();
let momentum = plan.schema().field_named(b"fP")?.unwrap();
let value = file.load_object(&plan)?;
drop(plan);
drop(file);
let record = value.record();
assert_eq!(record.f64(&energy)?, 10.5);
let p = record.record(&momentum)?;
assert_eq!(p.f64(&p.field_named(b"fX")?.unwrap())?, 1.25);
# Ok(())
# }
```

`SourceCatalog` retains actual class versions/checksums and qualified member/base
declarations separately from logical `Schema` and Rust `ValueMapping` views.
Missing catalog records are not fabricated. The known TObject base uses its own
version and available base-checksum evidence, with its provenance inspectable.
The logical record retains explicit TObject subrecords (`fUniqueID`, `fBits`),
nested `fP` and exact f64 values. `FieldHandle::children()` exposes record graph
relationships; handles are checked against the schema and enclosing record.
Loaded records retain storage/catalog charges and perform no later source I/O.
A manual `ValueMapping` can return borrowed views independent of its binding's
lifetime. Explicit source/interpretation changes remain a codec responsibility.

`DecoderRegistry::standard()` supplies the admitted target versions for these
physics classes and their bases. `register` rejects exact class/version
conflicts unless `RegistrationPolicy::Replace` is explicit. Built-in targets
require a matching supported version and checksum. Preparation freezes child
plans with their catalogs. It resolves dependencies before loading and
checks each encountered nested or base version independently.

External `DecoderFactory` implementations return `PreparedDecoder` via the
public `DecodeRequest::finish` helper. It admits the concrete plan allocation
and rejects foreign output-schema owners; factories cannot substitute a plan
for another source representation. `prepare_child`, bounded `DecodeContext`
reads/nested dispatch/workspace helpers, `Schema::record` and `RecordBuilder`
provide the complete support surface without file traversal or private storage.
Builders reject wrong/missing/duplicate fields and scalar types. Declared frames
must be fully consumed before immutable output is published. Failed work is
discarded; previously loaded values remain valid. Resource refusal permits
explicit retry after releasing storage or raising the owner's limit.

Catalogs, logical schemas, plan/control storage, working buffers, loaded values
and cooperating codec workspace share the file's budget. Caller-owned registry
configuration and arbitrary hidden allocations in custom code are excluded;
cooperating extensions reserve additional plan storage through the request's
budget and execution scratch through the context. Errors preserve original
causes and expose `object_context()` with class/version/checksum, key, stage,
observed mismatching version and accounting. Diagnostic class names are bounded
to 256 bytes with an explicit truncation flag; source catalog names remain exact.

The physics profile is the producer-backed bootstrap catalog and
counted object framing documented in the [physics corpus](../../../tests/fixtures/physics/README.md).
The standalone physics corpus covers ordinary objectwise records. An unrelated
key remains discoverable even when its object is unsupported.

## Read physics objects from a TTree

Unsplit physics event fields also use retained `EventBatch` values and the
same class plans and Record views as standalone loading:

```rust
use froot::{DecoderRegistry, ReadOptions, RootFile};
use froot::io::MemorySource;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let bytes = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/physics_events/events.root"));
let file = RootFile::from_source(MemorySource::new(bytes.as_slice()), ReadOptions::with_budget(200_000)?)?;
let keys = file.key_catalog();
let tree = file.open_tree(&keys.key_latest(b"events")?.unwrap())?;
let discovered = tree.schema().field_named(b"p4")?.unwrap();
let plan = tree.prepare_with_registry(&discovered, &DecoderRegistry::standard())?;
let field = plan.field().clone();
let mut reader = plan.reader(0..tree.entries(), 6, 10_000)?;
let batch = reader.try_next_batch()?.unwrap();
let columns = batch.column(&field)?.as_record()?;
let energy = columns.field_named(b"fE")?.unwrap();
assert_eq!(columns.column(&energy)?.as_f64()?, &[10.5, 11.5, 12.5, 13.5, 14.5, 15.5]);
let value = batch.row(0)?.record(&field)?;
assert_eq!(value.f64(&energy)?, 10.5);
# Ok(())
# }
```

`prepare` uses the standard registry; `prepare_with_registry` permits explicit
external configuration and freezes the selected class/child plans. The returned
`field()` and `schema()` describe the selected logical output. For physics this
is a new checked Record schema; a discovery handle cannot be used as its output
handle. `source_field()` retains the original tree-field metadata separately,
and `source_class()` exposes the actual class/catalog evidence. Preparation does
not grant support to an unrelated class because it has a known structural shape.

`Column::as_record()` returns `RecordColumns`, which navigate checked child
handles. Primitive children expose native `as_f64`, `as_u32` or `as_i32` slices;
row `record()` access and manual `ValueMapping` views borrow those same columns.
Nested bases and member scopes remain explicit. Retaining a batch keeps compact
native columns and source metadata, without retaining basket payload buffers.
There is no per-event owned physics-object allocation. Construction bitmaps are
admitted temporary workspace and are released before publication. Clones share
one charge and all view access remains free of source I/O.

The producer-backed event profile is unsplit `TBranchObject` 1 / `TLeafObject` 4
with virtual-class prefixes and TBasket 2 or 3 offset tables. Each entry
is bounded by validated offsets, then its class prefix, outer count and every
nested/base selector are checked independently. The source buffer map resets
per entry when used; baskets and requested batches do not establish reference
identity. This slice admits no object-reference graph, persistent TRef, runtime
derived-class substitution or null-object sentinel. Unsupported required
selectors/layouts stop the reader without codec retry or event skipping. A
failed batch is discarded; previously published batches remain immutable.

Record event/byte targets use decoded native row widths, independently of the
hard owner budget. Required complete baskets, metadata, columns, temporary
validation storage and codec workspace must coexist under that same budget.
Resource pressure can reduce a candidate batch to one complete event. Explicit
retry preserves the next unpublished entry; other failures terminate that reader.
Errors include tree-key/physical-field/attempted-entry context and available class
interpretation; an entry decode failure reports its exact entry range. Incomplete
custom output is rejected before later entries are decoded.

The TTree class catalog also retains the admitted standard pointer/STL metadata
declarations and raw ROOT schema-evolution rule strings needed by these files.
Those declarations do not enable their payload codecs. Schema rules are never
executed and never silently change the logical output. The
[physics event corpus](../../../tests/fixtures/physics_events/README.md) records exact
framing, producer expectations, traceable mutations and exclusions for the
unsplit objectwise event profile.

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

The standard decoder also prepares ordinary counted records from StreamerInfo.
It supports scalar i32, u32 and f64 members, persisted bases, and embedded
object records whose catalog version is unambiguous. Runtime frames must
match the prepared versions. Exact decoder registrations take precedence.
Known built-in decoder families and custom-only families require exact registrations.
`MetadataPolicy::Strict` requires `approve_conventional` with the exact class,
version and checksum for every unfamiliar conventional class in the plan.
`interpretation()` reports how an object or event field was prepared.

Automatic decoding assumes the payload follows the conventional layout
described by StreamerInfo. A custom streamer can violate that premise even
with plausible dictionary metadata. Use strict mode or register the class
as custom-only when its on-file encoding is uncertain.

For conventional output, `EncoderRegistry::register_conventional` accepts
the target class declarations and exact embedded child versions. One generic
plan writes bases and members in declaration order. The admitted writer profile
allows up to two direct base or embedded child plans per class. The target registry
resolves all child plans before bootstrap and keeps their declarations for
finalization. The
[conventional record fixture](../../../tests/fixtures/conventional_records/README.md)
qualifies standalone objects and unsplit TTree events with ROOT.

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
records the tested output transport. The [writing guide](../guide/writing.md#combine-datasets-and-directories)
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
