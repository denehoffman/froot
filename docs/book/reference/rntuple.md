# RNTuple layouts and attributes

## Discovery and native values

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
[shared locator fixtures](../../../tests/fixtures/rntuple_shared/README.md).

## Projections, aliases, and deferred fields

`RNTuple::prepare_members` selects literal paths within an admitted native
top-level field. Read and bind mappings using `plan.field()`. The projected
schema keeps records, collection offsets, fixed dimensions, and choice states.
Project a variant as a whole or provide a path through every alternative so
its tags retain their original meaning.

```rust
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rntuple_composites/producer.root");
# let file = froot::open(path)?;
# let ntuple = file.rntuple("events")?;
let nested = ntuple.schema().field_named(b"nested")?.ok_or("missing nested")?;
let plan = ntuple.prepare_members(&nested, &[&[b"_0", b"_1"]])?;
let mut reader = plan.reader(1..14, 4, 8192)?;
for batch in reader.batches() {
    println!("{:?}", batch?.entry_range());
}
# Ok(())
# }
```

`source_field_id()` maps projected handles to stored field IDs, and
`physical_columns()` reports required columns and their representation
alternatives. The reader fetches complete intersecting payload pages and the
index pages required to interpret their child coordinates. It can combine
selected ranges across clusters in one contiguous batch. The file budget
accounts for pages, assembly workspace, and retained batches. When pressure
prevents a complete entry, `try_next_batch()` returns `ResourceLimit` at the
same entry so the caller can release retained batches or change the limit and
retry. The [composite and pressure fixtures](../../../tests/fixtures/rntuple_composites/README.md)
exercise these reads against pinned ROOT producer data.

Automatic scans through `rows()`, `batches()` and scalar field iteration
can reuse validated page locations from the current cluster and a page
that spans batches. This applies to native scalar and fixed-array fields.
The scan splits up to 1 MiB of optional storage across the selected fields,
including bookkeeping, within the file budget. Under pressure it drops
this storage and retries the same entries before shortening the batch.
Explicit readers created through `prepare` keep their existing per-batch
page lifetime.

Stored projections retain their own field handles. `projection_source()` and
`alias_columns()` expose the references that share the underlying physical
storage. The reader selects the active representation independently in each cluster.
Footer schema additions appear in the same schema. Before a field's first
stored element, reads yield zero scalars and fixed-array elements, empty strings
and collections, absent optionals, or valueless variants. See the
[deferred field fixture](../../../tests/fixtures/rntuple_deferred/README.md).

## Streamed classes and source fixtures

ROOT-streamed `TLorentzVector` version 4 and `TVector3` version 3 fields use the
shared record columns and expose their source classes through `source_class()`
on the batch. The reader assembles complete class-body intervals from the
index and Byte columns before decoding. See the
[streamed physics fixture](../../../tests/fixtures/rntuple_streamed/README.md).
Use `open_rntuple_with_registry()` to bind an external streamed decoder.
The RNTuple uses its embedded StreamerInfo and the field's declared class
version to prepare an exact registration. See the
[custom streamer fixture](../../../tests/fixtures/rntuple_custom_streamers/README.md).
Objectwise `TClonesArray` version 4 fields bind their contained class from the
first serialized value. The shared sequence preserves the slot count and
validity, including trailing holes. See the
[objectwise clones fixture](../../../tests/fixtures/rntuple_clones/README.md).
For strings, `column.as_bytes()` preserves every byte. Call `utf8(row)` for
checked text conversion. See the [native field](../../../tests/fixtures/rntuple_native/README.md),
[split scalar](../../../tests/fixtures/rntuple_split/README.md), [string](../../../tests/fixtures/rntuple_strings/README.md),
[composite](../../../tests/fixtures/rntuple_composites/README.md),
[collection index](../../../tests/fixtures/rntuple_indexes/README.md), and
[optional and variant](../../../tests/fixtures/rntuple_choices/README.md) fixtures. See the
[alias and representation fixtures](../../../tests/fixtures/rntuple_aliases/README.md) for
stored projections and suppression across clusters.

## Read linked attribute sets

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
[linked attribute fixture](../../../tests/fixtures/rntuple_attributes/README.md).

## Declare output fields and attribute sets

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
owner's footer. See the [pinned ROOT attribute readback](../../../tests/fixtures/rntuple_attribute_write/README.md).

Consuming `finish()` writes the footer, anchor, and file directory, then
returns the supplied destination with its completion receipt. Pages carry
checksums and default to raw storage. For a standalone writer, use
`RNTupleWriteOptions::with_compression` with any supported
[output codec](../guide/writing.md#select-output-compression). This setting
applies to pages. The header, footer and page-list envelopes remain raw.
When writing several datasets in one file, the file writer supplies the
compression setting. See the [pinned ROOT readback](../../../tests/fixtures/rntuple_write/README.md)
and [mixed-file compression checks](../../../tests/fixtures/codec_profiles/README.md#writer-readback).

See the guide for everyday [field iteration](../guide/iteration.md#rntuple-fields)
and [schema-based skimming](../guide/writing.md#keep-selected-rntuple-entries).
The [RNTuple design](../../design/rntuple-milestone.md) details the format boundaries.
