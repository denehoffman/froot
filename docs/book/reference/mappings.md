# Typed mappings and writer inputs

## Borrow typed batch views

Implement `EventMapping` to use your own Rust types when reading a field.
Resolve names and shapes once in `bind`. In `bind_batch`, check the columns
and any value constraints before iterating over rows. Typed rows and bulk
views borrow the same storage.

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

## Map application data to writer inputs

`WriterInputMapping` binds application data to a named TTree writer input.
The mapping can borrow native columns from a typed view or buffers populated
by an explicit conversion. Name the output branch literally and provide all
declared leaves in order for a fixed leaf list.

```rust
use froot::{Error, PrimitiveSlice, WriterInput, WriterInputMapping};

struct EventNumbers<'a>(&'a [i32]);

impl WriterInputMapping for EventNumbers<'_> {
    fn bind(&self) -> Result<WriterInput<'_>, Error> {
        Ok(WriterInput::Scalars {
            branch: b"event_number",
            values: PrimitiveSlice::I32(self.0),
        })
    }
}

# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let mut writer = froot::FileWriter::new(std::io::Cursor::new(Vec::new()), b"events", b"event_number",
#    froot::WriteOptions::new(100_000, 16)?).map_err(|failure| failure.error)?;
let numbers = EventNumbers(&[101, 103, 106]);
writer.append_mapped(&numbers)?;
# assert_eq!(writer.finish().map_err(|failure| failure.error)?.entries, 3);
# Ok(())
# }
```

`append_input` takes the same descriptor directly. Input descriptors cover
scalar columns, fixed leaf lists, string bytes, and structured encoder input.
The writer checks the target's types, dimensions, row counts,
and required members. Rename or flatten fields by binding them to the desired
output names, and supply values for any new required columns before appending.
