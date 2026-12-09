# Writing ROOT files

## Write a scalar TTree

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

## Write a scalar RNTuple

Use `RNTupleWriter` for an RNTuple-only file. The [RNTuple reference](../reference/rntuple.md)
covers composite schemas, streamed fields, and linked attributes.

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

## Combine datasets and directories

Use `MultiFileWriter` to interleave appends to trees and RNTuples and add
standalone objects while the file is open. Handles belong to one file writer.
All targets share its memory limit and directory catalog. Use `add_rntuple`
with `RNTupleWriteTarget` to declare the fields and page and cluster targets.
`append_rntuple` accepts native or streamed columns in declaration order.
Use `create_rntuple_attribute_set` and `append_rntuple_attribute` for linked
attribute ranges, and `set_user_info` for tree-owned metadata. Read either
dataset through its directory's `open_tree` or `open_rntuple` method.
[Mixed-file verification](../../tests/fixtures/mixed_rntuple_writer/README.md)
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

## Publish a file on disk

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

## Write arrays, vectors, and strings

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
[pinned ROOT vector fixture](../../tests/fixtures/ttree_lorentz_vectors/README.md).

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

## Select output compression

Output defaults to raw. Use `WriteOptions::with_compression(WriteCompression::Zlib { level: 1 })`
to enable zlib for keys and baskets. Levels 1 through 9 are available with the
`zlib` feature. Raw fallback applies when compression offers no size reduction.
The owner charges the encoder workspace, basket compression buffers, and
metadata staging. Each append admits known finish capacity before accepting
entries.

See [memory, I/O, and finalization](../reference/resources.md) for append
failures, destination recovery, and parallel compression.
