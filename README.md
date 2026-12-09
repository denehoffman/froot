# froot

A Rust library project with CERN ROOT available for development and testing.

The implemented slices open finalized small ROOT 6.40.04 files and inspect
directory key descriptors from local, memory, or caller-provided storage.
Names, titles, classes, cycles, and physical record sizes remain separate.
Key inspection does not load object payloads; unknown classes are discoverable.
Directory views support explicit nested navigation and literal-name lookup with
latest or exact cycles. Missing keys return `None`; exact lookup never falls
back to a lower cycle. `/` and `;` in names do not infer paths or cycles.

An ordinary scalar TTree projection prepares one checked field handle and
returns retained event batches. It admits Boolean, signed and unsigned 8-,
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
let bytes = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/root_keys/keys.root"));
let file = RootFile::from_source(
    MemorySource::new(bytes.as_slice()),
    ReadOptions::with_budget(16_384)?,
)?;
for key in file.keys() {
    let key = key?;
    println!("{};{} ({})", String::from_utf8_lossy(key.name()),
        key.cycle(), String::from_utf8_lossy(key.class_name()));
}
# Ok(())
# }
```

```rust
use froot::{ReadOptions, RootFile};
use froot::io::MemorySource;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let bytes = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/root_keys/directories.root"));
let file = RootFile::from_source(MemorySource::new(bytes.as_slice()), ReadOptions::with_budget(32_768)?)?;
let root = file.root_directory();
let literal = root.key_latest(b"literal/slash;7")?.unwrap();
assert_eq!(literal.cycle(), 1);
let key = root.key_exact(b"nested", 1)?.unwrap();
let nested = root.open_directory(&key)?;
assert_eq!(nested.key_latest(b"same")?.unwrap().title(), b"nested value");
# Ok(())
# }
```

Use `open_rntuple` on the directory that owns a finalized `ROOT::RNTuple` key.
Discovery exposes the anchor version, field hierarchy, physical column encodings,
and cluster group entry ranges. `capabilities()` reports discovery, value reads,
and writes independently. The epoch-1, zero-feature baseline reads packed
Boolean and full-width integer and floating-point columns, including split
encodings and fixed arrays with one or more dimensions. Native records and
`std::vector` fields use the shared record and sequence columns, including nested
collections and fixed-array elements.
Native `std::optional` and `std::variant` fields expose their states through
`as_optional()` and `as_variant()`. For each row, `ChoiceValue` exposes an absent
optional, a valueless variant, or a present value with its case and row within
the compact child column.
Native strings, vectors, and optionals support Index32, Index64, SplitIndex32,
and SplitIndex64. Split indexes reconstruct their offsets within each page.
Strings pair the index with a Char column. Variants use the 96-bit Switch
column. Select a field from `schema()` and read into the same
retained `EventBatch` used for TTree. Use `prepare_mapping()` for a typed view.
Supported top-level fields remain readable when an unsupported encoding blocks
another field and its dependent aliases. Compatible shared page locators can
reuse one accounted packed page during decoding. See the
[shared locator fixtures](tests/fixtures/rntuple_shared/README.md).

`RNTuple::prepare_members` selects literal paths within an admitted native
top-level field. Read and bind mappings using `plan.field()`. The projected
schema keeps records, collection offsets, fixed dimensions, and choice states.
Project a variant as a whole or provide a path through every alternative so
its tags retain their original meaning.

```rust,ignore
let nested = ntuple.schema().field_named(b"nested")?.unwrap();
let plan = ntuple.prepare_members(&nested, &[&[b"_0", b"_1"]])?;
let mut reader = plan.reader(1..14, 4, 8192)?;
```

`source_field_id()` maps projected handles to stored field IDs, and
`physical_columns()` reports required columns and their representation
alternatives. The reader fetches complete intersecting payload pages and the
index pages required to interpret their child coordinates. It can combine
selected ranges across clusters in one contiguous batch. The file budget
accounts for pages, assembly workspace, and retained batches. When pressure
prevents a complete entry, `try_next_batch()` returns `ResourceLimit` at the
same entry so the caller can release retained batches or change the limit and
retry. The [composite and pressure fixtures](tests/fixtures/rntuple_composites/README.md)
exercise these reads against pinned ROOT producer data.

Stored projections retain their own field handles. `projection_source()` and
`alias_columns()` expose the references that share the underlying physical
storage. The reader selects the active representation independently in each cluster.
Footer schema additions appear in the same schema. Before a field's first
stored element, reads yield zero scalars and fixed-array elements, empty strings
and collections, absent optionals, or valueless variants. See the
[deferred field fixture](tests/fixtures/rntuple_deferred/README.md).
ROOT-streamed `TLorentzVector` version 4 and `TVector3` version 3 fields use the
shared record columns and expose their source classes through `source_class()`
on the batch. The reader assembles complete class-body intervals from the
index and Byte columns before decoding. See the
[streamed physics fixture](tests/fixtures/rntuple_streamed/README.md).
Use `open_rntuple_with_registry()` to bind an external streamed decoder.
The RNTuple uses its embedded StreamerInfo and the field's declared class
version to prepare an exact registration. See the
[custom streamer fixture](tests/fixtures/rntuple_custom_streamers/README.md).
Objectwise `TClonesArray` version 4 fields bind their contained class from the
first serialized value. The shared sequence preserves the slot count and
validity, including trailing holes. See the
[objectwise clones fixture](tests/fixtures/rntuple_clones/README.md).
For strings, `column.as_bytes()` preserves every byte. Call `utf8(row)` for
checked text conversion. See the [native field](tests/fixtures/rntuple_native/README.md),
[split scalar](tests/fixtures/rntuple_split/README.md), [string](tests/fixtures/rntuple_strings/README.md),
[composite](tests/fixtures/rntuple_composites/README.md),
[collection index](tests/fixtures/rntuple_indexes/README.md), and
[optional and variant](tests/fixtures/rntuple_choices/README.md) fixtures. See the
[alias and representation fixtures](tests/fixtures/rntuple_aliases/README.md) for
stored projections and suppression across clusters.

Use `attribute_sets()` to list an RNTuple's linked attribute sets in stored
order, then `open_attribute_set(name)` to open a schema-1.0 set through that
owner. The set's `fields()` describes its native user record. Read original
attribute row IDs with `reader(0..set.entries(), event_cap, byte_target)`. Each
batch exposes the stored half-open owner range through `range(row)` and native
values through `records()`.

For range queries, bind owner coordinates with `ntuple.entry_range(3..6)` and
pass the resulting range to `set.query(&range, relation, event_cap, byte_target)`.
`RNTupleAttributeRelation` supports containment in either direction and
intersection. Use `Contains` with a one-entry range for point coverage. Queries
skip empty ranges and return original row IDs and full stored ranges in stored
order. Pass those row IDs to `reader()` to load their user values. See the
[linked attribute fixture](tests/fixtures/rntuple_attributes/README.md).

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

`RNTupleWriter` creates an ordinary ROOT file with a fixed schema.
`new_native()` declares scalar and fixed array fields, and `append_fields()`
borrows matching columns in declaration order. Provide fixed array dimensions
outermost first and values in row order. The writer exposes its chosen encodings
through `physical_columns()`. `new()` and `append()` provide a single-field
`i32` convenience API. The options set the owner budget, page entry target,
and cluster entry target. `flush()` seals pending clusters and keeps the writer open.
Use `new_fields()` with `RNTupleWriteField::Bytes` for native strings.
`append_columns()` accepts them as `RNTupleInput::Bytes`, a slice of byte slices.
Declare native records, pairs, or vectors with `RNTupleWriteField`, and supply
member columns or sequence offsets and their child input with `RNTupleInput`.
Sequence offsets start at zero for each append and count child elements, including
when each element is a fixed array.
Use `RNTupleWriteField::Streamed` with `RNTupleStreamedClass::TLorentzVector` or
`RNTupleStreamedClass::TVector3` to select the class-body transport explicitly.
Supply the class's record columns through `RNTupleInput::Streamed`. The writer
admits these top-level targets alongside native scalars, fixed arrays, and
strings. Use `RNTupleWriteField::CustomStreamed` with an exact `EncodeTarget`
and `RNTupleWriter::new_fields_with_registry()` for externally registered
encoders. The encoder registry supplies output class declarations independently
of the decoder registry. For objectwise `TClonesArray` targets, call
`EncoderRegistry::register_clones()` with the contained class and the slot and
name bounds before opening the writer.
Optional input offsets advance by one for each present row. Variant inputs carry
`RNTupleVariantTag::Valueless` or an alternative and its index within the append's
compact child input.

Declare linked native attribute sets with `create_attribute_set(name, fields)`.
Each `append_attribute(name, start, length, values)` supplies one row in that
set's fixed user schema. Its half-open range must fit the owner entries already
accepted. A zero-length range at the current EOF is valid and stays there after
later appends. Finishing the writer completes the linked datasets before the
owner's footer. See the [pinned ROOT attribute readback](tests/fixtures/rntuple_attribute_write/README.md).

Consuming `finish()` writes the footer, anchor, and file directory, then
returns the supplied destination with its completion receipt. Pages carry
checksums and default to raw storage. With the `zlib` feature, choose
`RNTupleWriteOptions::with_compression(WriteCompression::Zlib { level: 4 })`
to compress pages with raw fallback. See the
[pinned ROOT readback](tests/fixtures/rntuple_write/README.md).

```rust
use froot::{RNTupleWriteOptions, RNTupleWriter};
use std::io::Cursor;

# fn main() {
let options = RNTupleWriteOptions::new(32_768, 3, 5).unwrap();
let sink = Cursor::new(Vec::new());
let mut writer = RNTupleWriter::new(sink, b"events", b"value", options).unwrap();
writer.append(&[-5, 0, 9]).unwrap();
writer.append(&[12]).unwrap();
let finished = writer.finish().unwrap();
assert_eq!(finished.entries, 4);
let bytes = finished.destination.into_inner();
assert_eq!(bytes.len() as u64, finished.extent);
# }
```

For a local file, use `RootFile::open(path, options)`. External implementations
use the public `ByteSource` trait without mandatory `Send`/`Sync` bounds;
`FileSource`, `MemorySource`, and `CursorSource` supply standard adapters.
Use `CursorSource::new(reader)` for a `Read + Seek` cursor. The adapter reads
from the supplied stream directly and captures its length by seeking to EOF.
Cloned adapters share one cursor and serialize each full seek-and-read operation.
Route concurrent access to that cursor through the adapter's clones.
Sequential readers also accept cursor types and custom sources that live on a
single thread.

The source must keep its bytes stable while the reader uses it. Empty ranges
through the captured EOF succeed without I/O. Detectable truncation produces
`UnexpectedEof` when a requested range becomes incomplete. `RootFile` adds the
absolute offset and requested length to the original I/O error. Failed reads
have unspecified buffer contents, and only complete buffers reach the parser.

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

Applications implement `EventMapping` to bind a typed view of a prepared logical
field. Preparation resolves names and shapes once; batch binding validates the
required columns and any value constraints before row iteration. Both typed
rows and bulk views borrow the same storage used by dynamic access:

```rust
use froot::{Error, ErrorKind, EventBatch, EventMapping, FieldHandle,
    PrimitiveType, ReadOptions, RootFile, Shape};
use froot::io::MemorySource;

struct Integers;
impl EventMapping for Integers {
    type Binding = FieldHandle;
    type Columns<'a> = &'a [i32];
    type View<'a> = &'a i32;

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        if field.shape() != Some(Shape::Primitive(PrimitiveType::I32)) {
            return Err(Error::codec(ErrorKind::InvalidRequest, "expected i32"));
        }
        Ok(field.clone())
    }
    fn bind_batch<'a>(field: &FieldHandle, batch: &'a EventBatch)
        -> Result<Self::Columns<'a>, Error>
    {
        batch.column(field)?.as_i32()
    }
    fn view<'a>(columns: &Self::Columns<'a>, row: usize) -> Self::View<'a> {
        &columns[row]
    }
}

# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let bytes = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ttree_i32/events.root"));
# let file = RootFile::from_source(MemorySource::new(bytes.as_slice()), ReadOptions::with_budget(32_768)?)?;
# let keys = file.key_catalog();
# let tree = file.open_tree(&keys.key_latest(b"events")?.unwrap())?;
# let field = tree.schema().field_named(b"value.I")?.unwrap();
let plan = tree.prepare(&field)?;
let mapping = plan.prepare_mapping::<Integers>()?;
let mut reader = plan.reader(0..tree.entries(), 6, 24)?;
let batch = reader.try_next_batch()?.unwrap();
let first = {
    let typed = batch.view_as(&mapping)?;
    assert_eq!(*typed.columns(), &[0, -1, 1, i32::MIN, i32::MAX, 42]);
    typed.rows().next().unwrap()
}; // The temporary typed wrapper does not own the returned row.
drop(mapping);
drop(plan);
assert_eq!(*first, 0); // Borrows batch, which is still alive.
# Ok(())
# }
```

Mappings can gather nested record members through checked `FieldHandle` children
and `RecordColumns`, exposing native primitive slices or custom borrowed rows.
Neither mappings nor their bindings require `Send`/`Sync`. A prepared mapping
rejects a batch from another schema or selection before calling application
binding code; a failed value check leaves the dynamic batch usable. Random typed
row access checks bounds. Batch validation errors retain the known dataset key,
physical field, entry range and current accounting. Row views may outlive mappings, readers and temporary
iterators, but cannot outlive their batch. Caller mapping code is responsible for
its declared validation and any allocations it makes.

Use `TypedBatch::try_map_rows` to apply fallible conversions to borrowed rows.
For example, pass `OutputEvent::try_from` and collect the results to build
owned rows with checked numeric narrowing. For strings, use the batch's
checked `utf8` accessors or validate the bytes in the conversion. A failure
from `try_map_rows` carries the source entry and leaves the batch usable.

`WriterInputMapping` binds application data to a named TTree writer input.
The mapping can borrow native columns from a typed view or buffers populated
by an explicit conversion. Name the output branch literally and provide all
declared leaves in order for a fixed leaf list.

```rust,ignore
struct EventNumbers<'a>(&'a [i32]);

impl WriterInputMapping for EventNumbers<'_> {
    fn bind(&self) -> Result<WriterInput<'_>, Error> {
        Ok(WriterInput::Scalars {
            branch: b"event_number",
            values: PrimitiveSlice::I32(self.0),
        })
    }
}

writer.append_mapped(&EventNumbers(typed.columns()))?;
```

`append_input` takes the same descriptor directly. Input descriptors cover
scalar columns, fixed leaf lists, string bytes, and structured encoder input.
The existing append checks enforce the target's types, dimensions, row counts,
and required members. Rename or flatten fields by binding them to the desired
output names, and supply values for any new required columns before appending.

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
`reader_with_cache` optionally retains recently used whole baskets within a
caller-specified byte target and the same file-owner budget. Reused storage
stays charged. Under pressure the reader releases the optional cache before
reducing the interval. Results are published only after every selected field
has been checked for the same entries.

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

The event cap and decoded-byte target guide sizing. Hard budget pressure reduces
the candidate batch down to one complete event before returning `ResourceLimit`.
The whole required basket must still fit alongside retained/output storage.
`try_next_batch()` preserves the next unpublished entry on resource refusal:
release retained batches or explicitly raise the file budget, then retry. The
`batches()` adapter reports one error and stops; dropping it permits explicit
resource retry. I/O/corruption/allocation errors terminate that reader. No failed
batch is published. Read errors preserve source causes/ranges and include a
`read_context` with dataset key, field index, attempted entries and accounting.

`ReadOptions::default()` samples an automatic finite Linux budget when the file
opens: `min(8_000_000_000, floor(4 * capacity / 5))`, where capacity is usable
physical RAM capped by detectable applicable cgroup ceilings and ancestors.
It uses total capacity, rather than current available/free memory, and records
the sampled numbers/controller kind in `budget_basis()`. Missing or unreliable
capacity information produces `Configuration` with an explicit-limit remedy.
`ReadOptions::with_budget(bytes)` bypasses detection and may exceed the automatic
cap. `budget_bytes()` on options now returns `Some(bytes)` for an explicit choice
or `None` for automatic selection; the resolved limit is in `accounting()`.

Detection maps process membership to cgroup v1/v2 mounts, follows visible
ancestors, decodes mount escapes, recognizes unlimited controls and distinguishes
expected root/inactive interfaces from unexpectedly missing controls. Kernel
interfaces follow the [cgroup v2 documentation](https://www.kernel.org/doc/html/latest/admin-guide/cgroup-v2.html),
[v1 memory documentation](https://www.kernel.org/doc/html/latest/admin-guide/cgroup-v1/memory.html)
and [MemTotal definition](https://www.kernel.org/doc/html/latest/filesystems/proc.html).
Namespaces can hide constraints and administrators can change limits after
sampling; the recorded basis is an opening-time observation.

Automatic detection uses the same owner controller under the policy's 8 GB
ceiling while sampling, with its input, path and fixed byte workspace charged.
It refuses opening if the resolved limit cannot cover the observed probe peak;
it never raises that limit to make a probe pass. Explicit opens skip this work.

`memory_budget()` returns the shared controller; `accounting()` reports live
allocations and active reservations, including controller/catalog metadata,
buffers and fixed byte workspace. Caller source storage, allocator overhead and
rounding, bounded diagnostics, ordinary runtime stacks and OS caches are excluded;
this is not an RSS limit. Independently opened files retain independent scopes.
`MemoryBudget::allocate_buffer` and `reserve` let cooperating code admit storage
and workspace. Buffer replacement admits old and new storage together; refusal
preserves the old data. Dropping storage/reservations releases their charges.

`set_limit` changes the owner's limit explicitly. Reducing it below live usage
preserves immutable data and blocks further admission until enough storage is
released or the caller raises the limit. Historical peaks and the opening-time
basis remain available. The coordinating thread owns budgets, buffer
reservations, catalogs, and file owners during parallel work.

Directory views borrow the file. `key_catalog()` returns owned immutable
metadata: cloning a catalog shares one charged allocation, and its descriptors
remain inspectable after directory views and the file reader are dropped. The
last catalog owner releases that storage. Tree metadata, schemas, prepared
plans, readers, basket input and retained batch output use this same controller. Lookup/raw
getters perform no hidden source I/O; foreign-file/wrong-directory descriptors
are rejected before navigation I/O.

Delivered format scope is 32-bit file positions, ROOT file version 64004,
directory header version 5 and key version 4, with uncompressed key lists and
directory headers. The admitted stored directory class label is `TDirectory`;
it is preserved even though ROOT presents that class as `TDirectoryFile`.
Unsupported structure produces an explicit error. The TTree profile adds TTree
20, TBranch 13, TLeaf 2 and version-1 scalar leaf subclasses. It reads
persisted TBasket 3 with large TKey 1004 seek fields inside small
files. Scalar fields use local fixed-width leaves, ordinary zero-feature
metadata, zero-based entries and fully persisted baskets.
Other branch classes/versions, nested branch layouts, tree auxiliary objects,
embedded baskets, displacement maps, external branch files,
other value types and nested-directory TTree opening remain subsequent work.
This is not the complete TTree release milestone.

The default `zlib`, `lz4`, `zstd`, and `lzma` features read compressed key
payloads, `StreamerInfo`, TTree baskets, and RNTuple pages and envelopes.
RNTuple metadata associations and present page checksums are verified before
publishing selected values. See the [RNTuple codec corpus](tests/fixtures/rntuple_codecs/README.md).
ROOT `ZL` blocks finish a zlib stream with
Adler-32 integrity. ROOT `L4` blocks verify the stored big-endian XXH64 over the
compressed bytes before raw-block decoding. ROOT `ZS` blocks verify a Zstandard
frame and its checksum when present. ROOT `XZ` blocks validate an XZ stream
through its data checks, index, and footer. Each block consumes its full input
and produces the declared length. Basket entries and offset tables are
interpreted after the entire unit is validated. Structure errors in decoded
data identify the stored key or basket. Each reader codec can be enabled on its
own. With `--no-default-features`, raw records work and required compressed
units report `Unsupported`. The qualified zlib workspace profile uses x86-64
with 64-bit pointers. Zstandard and XZ use statically linked, bundled Zstandard
1.5.7 and liblzma from XZ Utils 5.8.4 on x86-64 GNU/Linux. Building either native
codec requires a C compiler. Their allocation callbacks charge workspace to
the same file owner as the stored and decoded buffers. Writer compression
supports raw and zlib output.

Standalone root-directory `TLorentzVector` version 4 and `TVector3` version 3
objects now load as retained shared Record values, using an explicit decoder
registry. This is a separate operation from event-batch reading:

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

`DecoderRegistry::standard()` supplies only the admitted physics/base versions.
`register` rejects exact class/version conflicts unless `RegistrationPolicy::Replace`
is explicit. Unsupported versions/checksums never select a nearest/newest codec
or metadata fallback. Preparation freezes concrete child plans and their owned
catalog; dropping or changing the registry cannot change an existing plan.
Only objectwise transport is delivered here. Known dependencies resolve before
loading; each encountered nested/base version is independently checked.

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
counted object framing documented in the [physics corpus](tests/fixtures/physics/README.md).
The standalone physics corpus covers ordinary objectwise records. An unrelated
key remains discoverable even when its object is unsupported.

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
with virtual-class prefixes and TBasket 3 offset tables. Each entry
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
[physics event corpus](tests/fixtures/physics_events/README.md) records exact
framing, producer expectations, traceable mutations and exclusions for the
unsplit objectwise event profile.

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

`find_all_named()` yields matching links in stored order, including aliases.
`find_unique_named()` returns an error for duplicate names. Both operations
report incomplete lookup when a link's name is unknown. Use
`UserInfoEntry::name_bytes()` to inspect known names by position. Safely bounded
unavailable targets retain their class, location, reason, and available source
declaration. Snapshots and cloned loaded objects keep their file-owner budget
charges and can be inspected after the reader is dropped. See the
[UserInfo fixtures](tests/fixtures/ttree_user_info/README.md).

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
[dense collection corpus](tests/fixtures/clones_dense/README.md) for provenance,
independent ROOT readback and traceable failures. The
[sparse corpus](tests/fixtures/clones_sparse/README.md) verifies serialized slot
extent with fresh ROOT event state, including holes after dense events. The
[memberwise corpus](tests/fixtures/clones_memberwise/README.md) verifies the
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
this profile. See the [split clones corpus](tests/fixtures/clones_split/README.md).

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
[external consumer](tests/fixtures/custom_streamers/README.md) writes and reads a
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
[conventional record fixture](tests/fixtures/conventional_records/README.md)
qualifies standalone objects and unsplit TTree events with ROOT.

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
[split physics fixture](tests/fixtures/physics_split/README.md) records the
actual branch hierarchy and basket indexes verified by ROOT.

Physics output uses actual Rust framing, virtual object-leaf prefixes and
basket entry-offset tables, plus qualified StreamerInfo declarations. It shares
the existing seekable writer's finalization and flush guarantees. The
[physics output qualification](tests/fixtures/physics_write/README.md) records
pinned source fixtures and independent ROOT readback of every emitted member,
base ID, class version/checksum and signed zero. Multi-field output, other
transports and path publication remain later slices.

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
[standalone collections and unsplit event fields](tests/fixtures/clones_write/README.md).

The scalar writer creates one fixed-schema scalar TTree in an
owned or exclusively borrowed, initially empty `Write + Seek` destination.
`FileWriter::new` and `append` provide the signed `i32` shorthand:

```rust
use froot::{FileWriter, WriteOptions};
use std::io::Cursor;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let destination = Cursor::new(Vec::<u8>::new());
let mut writer = FileWriter::new(destination, b"events", b"value.I",
    WriteOptions::new(100_000, 7)?)
    .map_err(|failure| failure.error)?;
writer.append(&[1, 2, 3])?; // Borrow ends on return; copied storage is charged.
writer.flush()?; // Data flush only; the file remains incomplete and Open.
writer.append(&[4, 5])?;
let finished = writer.finish().map_err(|failure| failure.error)?;
assert_eq!(finished.entries, 5);
assert_eq!(finished.schema.dataset_name(), b"events");
let bytes = finished.destination.into_inner();
assert_eq!(finished.extent, bytes.len() as u64);
# Ok(())
# }
```

Use `FileWriter::new_scalar_tree` with an exact `PrimitiveType` for any admitted
scalar target. Append `PrimitiveSlice` values of that type with `append_scalars`.
For example, a `PrimitiveType::U64` target takes `PrimitiveSlice::U64(&values)`.
Reader columns expose typed accessors such as `as_u64` and `as_f32`, and
`as_primitive` exposes the same borrowed slice with its type. Integer widths,
signedness, and ordinary float bits are preserved through each direction.

Use `MultiFileWriter` to interleave appends to trees and RNTuples and add
standalone objects while the file is open. Handles belong to one file writer.
All targets share its memory limit and directory catalog. Use `add_rntuple`
with `RNTupleWriteTarget` to declare the fields and page and cluster targets.
`append_rntuple` accepts native or streamed columns in declaration order.
Use `create_rntuple_attribute_set` and `append_rntuple_attribute` for linked
attribute ranges, and `set_user_info` for tree-owned metadata. Read either
dataset through its directory's `open_tree` or `open_rntuple` method.
[Mixed-file verification](tests/fixtures/mixed_rntuple_writer/README.md)
The writer rejects duplicate names within a directory by default. Use
`KeyCycle::Next` for one higher than the greatest existing cycle or
`KeyCycle::Exact` for a specific free positive cycle. Names are literal bytes
within the supplied directory handle. Finishing returns the destination and a
receipt with entry counts for the declared trees and RNTuples.

Basket entry targets are nominal. An append can use shorter baskets to fit the
owner budget, and accepted data, indexes, and finish workspace remain charged.
Call `flush_tree` to release one tree's reusable payload buffers, or
`flush_object` to emit an accepted standalone object and release its encoded
payload. Both can run while the rest of the file is open.

```rust
use froot::{MultiFileWriter, PrimitiveSlice, PrimitiveType, WriteOptions};
use std::io::Cursor;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let mut writer = MultiFileWriter::new(Cursor::new(Vec::new()), WriteOptions::new(100_000, 7)?)
    .map_err(|failure| failure.error)?;
let analysis = writer.add_directory(&writer.root(), b"analysis")?;
let events = writer.add_scalar_tree(&analysis, b"events", b"x", PrimitiveType::I32)?;
let summary = writer.add_scalar_tree(&analysis, b"summary", b"total", PrimitiveType::U64)?;
writer.append_scalars(&events, PrimitiveSlice::I32(&[11, 12]))?;
writer.append_scalars(&summary, PrimitiveSlice::U64(&[2]))?;
let finished = writer.finish().map_err(|failure| failure.error)?;
assert_eq!(finished.entries(&events)?, 2);
assert_eq!(finished.entries(&summary)?, 1);
# Ok(())
# }
```

Use `PathWriter` to publish a completed file at a filesystem path. It exposes
the coordinated writer's tree, RNTuple, object, and directory operations. `finish`
completes and flushes the file in private sibling staging before publishing the
final pathname. The default policy keeps any existing target, including one
created concurrently. Select `ReplacePolicy::ReplaceExisting` to let readers
opening the path switch atomically from the old file to the completed file.

```no_run
use froot::{Durability, PathWriteOptions, PathWriter, PrimitiveSlice, PrimitiveType, ReplacePolicy, WriteOptions};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let write = WriteOptions::new(100_000, 7)?.with_durability(Durability::Published);
let options = PathWriteOptions::new(write).with_replace_policy(ReplacePolicy::ReplaceExisting);
let mut writer = PathWriter::create("events.root", options)?;
let events = writer.add_scalar_tree(&writer.root(), b"events", b"x", PrimitiveType::I32)?;
writer.append_scalars(&events, PrimitiveSlice::I32(&[11, 12]))?;
let finished = writer.finish()?;
assert_eq!(finished.entries(&events)?, 2);
assert!(finished.progress.directory_synced());
# Ok(())
# }
```

Path publication is qualified on Linux with procfs and an existing, readable
and writable directory on a local filesystem that supports the selected atomic
operation. The default uses a hard link and explicit replacement uses a rename.
Other writers may compete for the final target. Keep the resolved parent and
the private staging entry in place while the writer is open.
[Linux link(2)](https://man7.org/linux/man-pages/man2/link.2.html),
[Linux rename(2)](https://man7.org/linux/man-pages/man2/rename.2.html).

`PathWriter` charges its path workspace to the same memory budget as the
coordinated writer. Paths returned in errors and abort receipts are
caller-owned diagnostics.

The default `Durability::Flushed` completes and flushes the file. With
`Durability::FileSync`, `finish` also synchronizes the staged file before
publishing it. `Durability::Published` additionally synchronizes the parent
directory after publication and staging cleanup. The writer probes the
requested operations before writing ROOT data. The guarantees depend on the
filesystem and storage backing those operations. [Linux fsync(2)](https://man7.org/linux/man-pages/man2/fsync.2.html).

`PathWriteError::progress` reports file synchronization, publication, and
directory synchronization separately. A late directory sync error can report
a visible, complete target with its directory sync unconfirmed. If cleanup
failed too, the error includes that cause and the remaining staging path.
Explicit `abort` reports cleanup errors, and dropping an open writer only
attempts staging cleanup. Use `with_retained_staging` for inspection after an
explicit abort or a failure before publication.

For a supplied seekable destination, use `MultiFileWriter::new_with_sync` to
provide an explicit file sync operation for `Durability::FileSync`. The
operation runs on the empty destination to check support and again after
finalization and flush. A terminal failure returns the supplied destination
and the stage it reached.

Use `FileWriter::new_leaflist_tree` to declare the members of one fixed-width
branch as `FixedLeaf` values in ROOT leaf order. An empty dimension slice
declares a scalar. Append columns in that order with `append_leaflist`, using
`LeafValues::Scalar` for scalars and `LeafValues::FixedArray` for arrays.
Every array column retains its exact dimensions and stores entries in row-major
order. The writer checks all column types, dimensions and row counts before
accepting the append.

Discover fixed array dimensions with `FieldHandle::dimensions` and borrow
native values through `Column::as_fixed_array` or `EventRow::fixed_array`.
For a multi-leaf branch, use `Column::as_record` or `EventRow::record` to access
children in leaf order. A child can also be passed to `tree.prepare`, whose
explanation names the physical branch that supplies the complete basket.

For counted arrays, `Column::as_primitive_sequence` borrows native values and
entry offsets in logical elements. Each element can have fixed inner
dimensions, available through `inner_dimensions`. The reader matches arrays
and their signed i32 counters by entry even when their baskets have different
boundaries. `explain().branches()` lists the physical counter dependency.

Use `CountedTreeWriter::new` to declare one signed i32 counter and its dependent
primitive branches. Each branch has its own basket entry target. Each call to
`append` supplies the counter column and a `CountedValues` column for every
declared branch. The writer checks the counts, offset coverage, exact
primitive types and fixed inner dimensions before accepting the append.
A borrowed `PrimitiveSequenceColumns` view converts directly into counted
writer input.

The same sequence views read ordinary objectwise ROOT `std::vector` values
from TTree branches, standalone keys, and qualified embedded record members.
A vector uses a different wire layout from a counted leaf-list array. The
pinned dictionary covers Boolean, signed and unsigned 8-, 16-, 32- and 64-bit
elements and both floating-point widths. The Linux producer uses
`vector<char>` for signed 8-bit values.

To write vectors, use `EncodeTarget::primitive_vector` and register the
element type and a maximum row length with
`EncoderRegistry::register_primitive_vector`. A standard `FileWriter`
can append native slices using `append_primitive_vectors`, or accept a
structural batch through `append_records(batch.record_columns()?)`.
Use `write_primitive_vector` on a standalone object writer.
Conventional object targets can declare vector members with
`MemberDeclaration::primitive_vector` and use the same child registry.

TTree branches of `std::vector<TLorentzVector>` expose a sequence of version-4
records with the original elements and their nested `TVector3` and `TObject`
members. Use `Column::as_sequence` on a branch or the `values` sequence on a
standalone object. For writes, register a row limit with
`EncoderRegistry::register_lorentz_vector` and select
`EncodeTarget::objectwise(b"vector<TLorentzVector>", 6)`. Pass shared record
columns to `append_records` or a standalone record to `write_object`. See the
[pinned ROOT vector fixture](tests/fixtures/ttree_lorentz_vectors/README.md).

Read `std::string`, `TString`, and ordinary ROOT `/C` leaves with
`Column::as_bytes`, `EventRow::bytes`, or the standalone record byte view.
The `utf8` methods validate text separately. The string class encodings retain
embedded zeros and arbitrary bytes. A `/C` leaf retains the bytes before its
C terminator and can represent an empty value with a zero-width basket entry.

To write either class, choose `StringEncoding` with `EncodeTarget::string`
and register a maximum byte length with `EncoderRegistry::register_string`.
Use `append_strings` on a tree writer or `write_string` on a standalone
object writer. For a `/C` branch, use `FileWriter::new_cstring_tree` and
`append_strings`. This target rejects embedded zeros before accepting rows.
Dataset and key names follow their own metadata rules.

Declare literal tree/field names and the scalar target before appending, including
for an empty tree. Names preserve bytes; empty/NUL names and format-incompatible
key widths are rejected. The row count per basket is explicit and independent
of the owner limit. `WriteOptions::automatic(rows)` uses the reader's automatic
capacity policy; `new(bytes, rows)` bypasses detection with an explicit limit.
`schema()`, `accounting()` and `memory_budget()` expose the fixed target and its
one file-owner scope. No calibrated default basket target is implied.

Output defaults to raw. Use `WriteOptions::with_compression(WriteCompression::Zlib { level: 1 })`
to enable zlib for keys and baskets. Levels 1 through 9 are available with the
`zlib` feature. Raw fallback applies when compression offers no size reduction.
The owner charges the encoder workspace, basket compression buffers, and
metadata staging. Each append admits known finish capacity before accepting
entries.

Preflight checks admit pending payload, replacement indexes with old/new storage
coexisting, and known final output extents before changing append/output state.
Resource rejection here preserves `Open`. Once encoding or output mutation has
begun, I/O failure makes the writer terminal `Failed`; further append/flush/finish
cannot repair it or emit more format bytes. Errors retain the original cause,
known entry progress and the charged target schema. Do not retry a failed append.

Finish streams tree/branch/leaf metadata, built-in StreamerInfo declarations,
directory keys and free-tail bookkeeping, patches the header, then flushes. The
writer reserves bounded finish framing workspace and conservatively accounts
the shared immutable built-in declarations per owner. Growing indexes remain
charged; this makes no constant-memory claim for unlimited basket counts.
Raw metadata streams through seek patches in the destination. The zlib writer
stages one metadata key at a time in charged memory. The declaration table
contains class names, versions, members and checksums. Rust encodes all strings,
object framing, references, indexes and file bookkeeping.

Finish and abort consume the writer and return the supplied destination on both
success and failure. `WriteFailure` exposes `destination`, `error` and `progress`.
Successful `Finished` also includes the target schema, file version, entries and
extent. `Incomplete`, `Finalized` and `Flushed` progress distinguish incomplete
direct output from fully emitted metadata whose final flush failed. No supplied
bytes are deleted/truncated by abort. Drop performs no I/O or finalization.
Caller input, destination storage, allocator overhead and bounded diagnostics
are excluded from the working-memory limit. Retained schemas keep their charges.

This TTree writer selects narrow or wide ROOT positions as the file grows. It
uses cycle 1, ordinary scalar baskets, and the pinned built-in
class declarations. It writes a deterministic timestamp and nil file UUID;
reference graphs and process-ID transport are outside this profile. Multiple
datasets/directories, other values/codecs, append/update, path publication and
durability requests remain later tickets. `Write::flush` is the achieved guarantee.

## Cooperative cancellation

Pass a shared `CancellationToken` through `ReadOptions::with_cancellation` or
`WriteOptions::with_cancellation`. Calling `cancel` on any clone requests
cancellation. An in-flight synchronous source, codec, or destination call can
finish. froot checks the token before starting further work and before handing
back a completed batch or publishing a path.

A cancelled reader releases its pending batch and optional cache. Batches
already returned remain usable. `next_entry()` identifies where to start a
new read with a fresh token.

After cancellation is observed on an open writer, it enters `Failed` and
releases pending output storage. Terminal abort or finish reports
`ErrorKind::Cancelled` with entry progress. A supplied destination comes back
with the bytes it received. If cancellation arrives during a successful path
publication, the error reports the published file and preserves it.

## Bounded parallel reads and compression

Reads and writes use a single worker by default. For an ordinary primitive
branch, use `PreparedRead::parallel_reader` with `ParallelOptions`. The
source must implement `Send + Sync`. Workers fetch complete baskets into
independent buffers, and the caller thread validates, decodes, and publishes
batches in entry order. Use `reader` for projections and custom decoder plans.

For native scalar, fixed-array, byte string, and ROOT-streamed RNTuple fields,
use `RNTuplePreparedRead::parallel_reader`. A `Send + Sync` source supplies
page bytes to bounded workers, which verify the stored checksums. Page
decompression, custom class decoding, and ordered batch publication stay on
the caller thread. Composite projections and linked attributes use `reader`.

For zlib output, set `WriteOptions::with_parallel_compression` for TTree and
coordinated files, or `RNTupleWriteOptions::with_parallel_compression` for a
standalone RNTuple. Workers compress independently framed blocks. Record
encoding, cursor writes, and file finalization stay on the caller thread, so
sequential encoders and destinations remain usable.

Both routes admit worker storage through the file's memory budget before
launch. The worker count caps each group of in-flight blocks, baskets, or pages. The
byte limit also covers completed results waiting to be consumed. Optional
parallel work gives way to sequential execution under memory pressure. A
cancelled or failed group releases unpublished work after its running calls
return.

## Development

The minimum supported Rust version is 1.88. The combined TTree and RNTuple
runtime profile is qualified on `x86_64-unknown-linux-gnu`.
[Qualification details](docs/research/rntuple-linux-qualification.md)

The [release qualification report](docs/research/release-qualification.md)
tracks independent corpus coverage and the remaining release gates.

The [primitive TTree benchmark](benchmarks/ttree_primitives/README.md) reproduces
qualified froot, ROOT, and uproot timings from fresh processes.
The [RNTuple benchmark matrix](benchmarks/rntuple_matrix/README.md) covers native
collections, streamed classes, and linked attribute sets.

The Nix flake provides Cargo, rustc, Clippy, rustfmt, rust-analyzer, ROOT,
CMake, pkg-config, and a C++ compiler. `flake.lock` pins the environment.

Enter the shell explicitly with:

```sh
nix develop
```

For automatic activation, use direnv with its shell hook enabled:

```sh
printf 'use flake .\n' > .envrc
direnv allow
```

The local `.envrc` is excluded by the author's global Git ignore.
nix-direnv caches the environment when installed. Its cache lives in `.direnv/`.

Inside the environment:

```sh
cargo check
cargo test
root-config --version
root -l -b -q
```

ROOT's interpreter can run C++ macros to generate and inspect test fixtures.
`ROOTSYS` points to the ROOT installation. The Rust library itself has no ROOT
dependency.

Routine checks require no ROOT installation:

```sh
cargo check --locked
cargo test --locked
python3 tests/fixtures/root_keys/generate.py --check
python3 tests/fixtures/rntuple_i32/verify.py --check
python3 tests/fixtures/rntuple_native/verify.py --check
python3 tests/fixtures/rntuple_strings/verify.py --check
python3 tests/fixtures/rntuple_composites/verify.py --check
python3 tests/fixtures/rntuple_choices/verify.py --check
python3 tests/fixtures/rntuple_split/verify.py --check
python3 tests/fixtures/rntuple_indexes/verify.py --check
python3 tests/fixtures/rntuple_aliases/verify.py --check
python3 tests/fixtures/ttree_i32/generate.py --check
python3 tests/fixtures/ttree_user_info/verify.py --check
python3 tests/fixtures/ttree_lz4/verify.py --check
python3 tests/fixtures/ttree_zstd/verify.py --check
python3 tests/fixtures/ttree_xz/verify.py --check
python3 tests/fixtures/multi_file_writer/verify.py --check
python3 tests/fixtures/path_writer/verify.py --check
python3 tests/fixtures/physics/generate.py --check
python3 tests/fixtures/physics_events/generate.py --check
python3 tests/fixtures/clones_dense/generate.py --check
python3 tests/fixtures/clones_sparse/generate.py --check
python3 tests/fixtures/clones_write/verify.py --check
python3 tests/fixtures/ttree_write/metadata.py --check
python3 tests/fixtures/physics_write/metadata.py --check
python3 tests/fixtures/physics_write/verify.py --check
```

Pinned producer/readback checks run separately:

```sh
direnv exec . python3 tests/fixtures/root_keys/generate.py --verify
direnv exec . python3 tests/fixtures/rntuple_discovery/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_i32/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_native/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_strings/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_composites/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_choices/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_split/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_indexes/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_aliases/verify.py --verify
direnv exec . python3 tests/fixtures/rntuple_write/verify.py --verify
direnv exec . python3 tests/fixtures/ttree_i32/generate.py --verify
direnv exec . python3 tests/fixtures/ttree_user_info/verify.py --verify
direnv exec . python3 tests/fixtures/ttree_lz4/verify.py --verify
direnv exec . python3 tests/fixtures/ttree_zstd/verify.py --verify
direnv exec . python3 tests/fixtures/ttree_xz/verify.py --verify
direnv exec . python3 tests/fixtures/multi_file_writer/verify.py --verify
direnv exec . python3 tests/fixtures/path_writer/verify.py --verify
direnv exec . python3 tests/fixtures/physics/generate.py --verify
direnv exec . python3 tests/fixtures/physics_events/generate.py --verify
direnv exec . python3 tests/fixtures/clones_dense/generate.py --verify
direnv exec . python3 tests/fixtures/clones_sparse/generate.py --verify
direnv exec . python3 tests/fixtures/clones_write/verify.py --verify
direnv exec . python3 tests/fixtures/ttree_write/metadata.py --verify
direnv exec . python3 tests/fixtures/ttree_write/verify.py --verify
direnv exec . python3 tests/fixtures/physics_write/metadata.py --verify
direnv exec . python3 tests/fixtures/physics_write/verify.py --verify
```

See [the fixture corpus](tests/fixtures/root_keys/README.md) for regeneration,
provenance and traceable malformed variants. Container framing follows ROOT's
[TFile layout](https://root.cern.ch/doc/v640/TFile_8cxx_source.html) and
[directory key-list reader](https://root.cern.ch/doc/v640/TDirectoryFile_8cxx_source.html),
with the admitted layout checked against the pinned producer bytes.
The [i32 TTree corpus](tests/fixtures/ttree_i32/README.md) records its pinned
producer, expected values, framing evidence, basket inventories and exclusions.
The [scalar corpus](tests/fixtures/ttree_scalars/README.md) verifies every scalar
target and its exact values in fresh Rust output with pinned ROOT.
The [fixed leaf-list corpus](tests/fixtures/ttree_fixed/README.md) verifies array
dimensions, member layouts, and exact basket bytes with pinned ROOT.
The [counted-array corpus](tests/fixtures/ttree_counted/README.md) verifies
shared counters and unequal basket boundaries with pinned ROOT.
The [primitive vector corpus](tests/fixtures/ttree_vectors/README.md) verifies
all eleven vector families and an embedded vector with pinned ROOT.
The [string corpus](tests/fixtures/ttree_strings/README.md) verifies the three
string transports, non-UTF-8 values, and length boundaries with pinned ROOT.
The [zlib corpus](tests/fixtures/ttree_zlib/README.md) records compressed key
and basket layouts, dependency features, and independent ROOT readback.
The [LZ4 corpus](tests/fixtures/ttree_lz4/README.md) records stored checksums,
compressed key and basket extents, a raw fallback key, and independent ROOT readback.
The [Zstandard corpus](tests/fixtures/ttree_zstd/README.md) records checksummed
and ordinary frames, native dependency provenance, and independent ROOT readback.
The [XZ corpus](tests/fixtures/ttree_xz/README.md) records stream extents, index
and footer positions, native dependency provenance, and independent ROOT readback.
The [multi-branch corpus](tests/fixtures/ttree_projection/README.md) records
unequal basket boundaries and ROOT readback of Rust output from a projection.
The [writer qualification](tests/fixtures/ttree_write/README.md) verifies fresh
Rust outputs independently with ROOT and records reproducible output hashes.
The [seeded RNTuple corpus](tests/fixtures/rntuple_generated/README.md) records
pinned inputs, generated output hashes, and single-byte malformed replays.

Build the Rust library with `nix build` and format the flake with `nix fmt`.
