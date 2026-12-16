# Writer options and layouts

Use [`froot::create`](../guide/writing.md) for local files with default
settings. `PathWriter::create` lets you choose compression, replacement and
durability. For an in-memory file or a custom destination, supply a
`Write + Seek` implementation to one of the writers below.

## TTree skims

A skim can mix primitive scalars, fixed-size primitive arrays, counted arrays
with stored `i32` or `u32` counters, primitive `std::vector` branches,
and unsplit `TBranchObject` branches for
`TLorentzVector`, `TVector3`, and `TClonesArray` of either vector class.
Clone arrays keep their slot positions, holes, and lower bounds. froot writes
them objectwise, including when the input used memberwise streaming.
For a projected skim, use the selection's schema and include each counter
before the branches that depend on it. An unsupported branch produces a
setup error with the branch name. Each row must contain every declared branch.

For a tree containing a custom unsplit object class, register its
[encoder and declarations](objects.md) and use
`output.create_tree_with_registry("events", source.schema(), &encoders)?`.
The same method works on a writable directory. A branch supplies its class
name, so the registry must select one output version of that class. Missing
or ambiguous targets fail before the tree is added. The registry can be
dropped once the writer has prepared the tree.

You can finish a file with zero accepted rows and reopen the tree with its
declared branches. On a zero-entry tree
`rows()` and `batches()` return empty iterators. Preparing a specific
`TClonesArray` decoder requires at least one stored entry to identify
the element class.

Use `skim.set_user_info(Some(&builder))` to attach metadata or
`skim.copy_user_info(&info)` to copy a supported list returned by
`source.load_user_info()`. The copy keeps link options and shared references,
including strings shared between maps and nested lists. Use
`skim.copy_user_info_selected(&info, &[0, 2])` to copy specific links in order
when a file also contains unsupported classes. With ROOT 6.40.00, remove
duplicate top-level links in memory before destroying a tree with shared
UserInfo targets.
[UserInfo classes](objects.md#read-ttree-userinfo)

## Mixed branch inputs

For an object column, use `create_tree_from_branches` with
`TreeBranchTarget::Object(TreeObject::LorentzVector)`, `TreeObject::Vector3`,
or `TreeObject::ClonesArray`. Pass the matching
`TreeBranchValues::Object(records)` to `append_branch_columns`. Each
clone-array branch must keep the same element class across all appends.

Use `create_tree_from_branches` when the tree also has counted arrays. Declare
the counter branch first and pass its zero-based declaration index in
`TreeBranchTarget::Counted`. Several arrays can share a counter. Append a
`TreeBranchValues::Scalar` or `TreeBranchValues::Counted` for each branch
with `append_branch_columns`. Counted offsets index logical elements, and
the consecutive offset differences must match the stored counter column.

## RNTuple skims

`create_rntuple` derives native fields, fixed arrays, records, collections,
strings, optionals and variants when the source has a writable layout.
[Linked attributes](rntuple.md) require their own entry mapping.

## Declare a scalar TTree in a supplied destination

The scalar writer creates one fixed-schema scalar TTree in an
owned or exclusively borrowed, initially empty `Write + Seek` destination.
Use `FileWriter::new` and `append` for a single `i32` branch.

```rust
use froot::{FileWriter, WriteOptions};
use std::io::Cursor;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let destination = Cursor::new(Vec::<u8>::new());
let mut writer = FileWriter::new(destination, b"events", b"value.I",
    WriteOptions::new(100_000, 7)?)
    .map_err(|failure| failure.error)?;
writer.append(&[1, 2, 3])?;
writer.flush()?; // Flush buffered data and keep writing.
writer.append(&[4, 5])?;
let finished = writer.finish().map_err(|failure| failure.error)?;
assert_eq!(finished.entries, 5);
assert_eq!(finished.schema.dataset_name(), b"events");
let bytes = finished.destination.into_inner();
assert_eq!(finished.extent, bytes.len() as u64);
# Ok(())
# }
```

Choose branch names and scalar types up front so an empty tree still has a
schema. Names preserve exact bytes. The writer rejects empty names, embedded
NULs and names too long for their ROOT key. `WriteOptions::automatic(rows)`
detects available memory. `WriteOptions::new(bytes, rows)` sets a fixed
budget. Both take a target number of rows per basket. Inspect the declared
schema with `schema()` and the file budget with `accounting()` or
`memory_budget()`.

Use `FileWriter::new_scalar_tree` with an exact `PrimitiveType` for any supported
scalar target. Append `PrimitiveSlice` values of that type with `append_scalars`.
For example, a `PrimitiveType::U64` target takes `PrimitiveSlice::U64(&values)`.
Reader columns expose typed accessors such as `as_u64` and `as_f32`, and
`as_primitive` exposes the same borrowed slice with its type. Integer widths,
signedness, and ordinary float bits are preserved through each direction.

## Declare a scalar RNTuple in a supplied destination

Use `RNTupleWriter` for an RNTuple-only file. The [RNTuple reference](rntuple.md)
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
attribute ranges, and `set_user_info` for tree-owned metadata. Open either
dataset from the finished file by name with `tree` or `rntuple`.
[Mixed-file verification](../../../tests/fixtures/mixed_rntuple_writer/README.md)
The writer rejects duplicate names within a directory by default. Use
`KeyCycle::Next` for one higher than the greatest existing cycle or
`KeyCycle::Exact` for a specific free positive cycle. Names are literal bytes
within the supplied directory handle. froot lists output keys by name and
then by decreasing cycle. A copied directory can have a different key order
from its source. Finishing returns the destination and a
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

## Set publication and durability policies

Use `PathWriter::create(path, options)` to set filesystem publication options.
`finish` completes and flushes the file in a temporary file next to the
requested destination before publishing it. The default policy keeps any existing target, including one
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

Path publication uses an existing, readable and writable directory on a
filesystem that supports the selected atomic operation. The default uses a
hard link and explicit replacement uses a rename. Linux anchors sibling
operations through procfs. macOS and Windows use the resolved parent path
and verify that it still identifies the opened directory before publishing.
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
requested operations before writing ROOT data. Windows supports file
synchronization and reports directory synchronization as unsupported.
The guarantees depend on the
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
from TTree branches, standalone keys, and supported embedded record members.
A vector uses a different wire layout from a counted leaf-list array. The
pinned dictionary covers Boolean, signed and unsigned 8-, 16-, 32- and 64-bit
elements and both floating-point widths. The Linux producer uses
`vector<char>` for signed 8-bit values.

For a skim, pass the input schema to `create_tree` and append rows as usual.
The writer keeps primitive vector branches as vectors, including when
reading Geant4's `TBranchElement` v1 and vector v4 dictionaries. Output uses
`TBranchElement` v10 and vector v6. No separate counter is needed.

To declare a vector from scratch, use `EncodeTarget::primitive_vector` and register the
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
[pinned ROOT vector fixture](../../../tests/fixtures/ttree_lorentz_vectors/README.md).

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

## Compression settings

For a complete example, see [select output compression](../guide/writing.md#select-output-compression).

| Setting | Cargo feature | ROOT setting |
| --- | --- | --- |
| `WriteCompression::Raw` | Always available | 0 |
| `WriteCompression::Zlib { level: 1 }` | `zlib` | 101–109 |
| `WriteCompression::Lz4` | `lz4` | 401 (fast LZ4) |
| `WriteCompression::Zstd { level: 5 }` | `zstd` | 501–509 |
| `WriteCompression::Xz { level: 7 }` | `lzma` | 201–209 |

Choose a level from 1 to 9 for zlib, Zstandard or XZ. LZ4 uses its fast
encoder and takes no level. Each key or basket stays raw if the compressed
bytes and headers would take at least as much space.

With the default features, froot uses libdeflate for zlib levels 2 through 9
on supported native platforms. Level 1 uses miniz. Without `libdeflate`,
miniz handles all nine levels. Both produce ROOT zlib streams. Output size
and compressed bytes can vary with the encoder, even at the same level.

A 64 KiB RNTuple page fits in a single compression block. froot divides
larger pages into roughly equal blocks to avoid a tiny final block. If
any block fails to shrink, the whole page stays raw. The writer reserves
codec workspace before starting the file and accounts for staging buffers
as they grow.

See [memory, I/O, and finalization](resources.md) for append
failures, destination recovery, and parallel compression.
