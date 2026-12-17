# UserInfo, named objects, and user metadata

Decision ticket: [Design UserInfo, named-object, and user-metadata access](https://github.com/denehoffman/froot/issues/10).

The user confirmed the shared understanding and approved updating, committing,
and pushing these documents. The canonical decision is the
[resolution comment](https://github.com/denehoffman/froot/issues/10#issuecomment-6124757974).
This document is its local design asset. Names and helper signatures are
illustrative; the ergonomic prototype will test their exact form. No production
implementation is included.

## Confirmed direction

- Make metadata part of its owner's normal interface: UserInfo on its TTree,
  directory keys/objects on their directory, and future attributes on their
  RNTuple. Do not introduce a separate metadata entry layer or flatten attachment
  points into a universal string map.
- Enumerate directory key descriptors before loading object payloads. Expose
  stored key name/title/class/cycle. Default lookup selects the latest stored
  cycle; an explicitly requested cycle must match exactly. Keep key identity
  separate from any name/title belonging to its payload object.
- Load objects explicitly and fallibly into retained immutable storage. Views
  of successfully loaded metadata perform no hidden file I/O and survive reader
  destruction while their owner is retained. Account for retained metadata
  rather than treating it as free memory.
- Reuse the existing codec registry, source schemas, and shared structural values
  for dynamic inspection and convenient typed views. Do not require a native
  Rust struct for every class or force standalone metadata into an event dataset.
- Expose tree UserInfo as an optional ordered list, preserving absent versus
  present-empty, entry order/options, duplicate names, and supported object
  aliases. Reads do not create a missing list. Null references are preserved
  where supported without inventing nullable TList slots.
- Provide all-match name lookup and checked unique lookup that reports ambiguity,
  alongside positional/field access. Name conveniences follow known class
  semantics or explicit mappings, not a universal assumed TNamed field.
- Keep unavailable objects observable through descriptors when they can be
  isolated with required framing/reference consistency. Never silently drop
  them or replace them with null. Fail the metadata load when safe isolation
  cannot be established; independent directory descriptors remain enumerable.
- Copy metadata by decoding and re-encoding supported values, preserving admitted
  types/properties, list order/options, and context-local aliases. Unsupported
  required content is an error rather than opaque relocation or silent omission.
  Caller-selected subsets are explicit transformations.
- Construct metadata through explicit builders over the shared values, declaring
  actual class/type information and list options/properties. Object handles can
  express two list links to the same object without duplicating it. Loaded
  reader metadata remains immutable.
- Set, replace, or clear UserInfo through the tree's writer interface while the
  file is Open, including after event appends and before finalization begins.
  Clearing restores absence; an empty supplied list preserves present-empty.
  Accepted metadata is an immutable retained snapshot.
- Preserve classic ROOT byte strings and provide checked text access. Reject
  unrepresentable names/options instead of trimming, replacing, or truncating
  them, including options that ROOT would truncate at embedded zero bytes.
- Future RNTuple attributes retain set schema, original entry ranges, overlapping
  entries, and zero-length empty ranges. Offer all-entry access and explicit
  range queries; detailed format execution remains the RNTuple decision.
- Support explicit named-object cycle policies in new files: default duplicate
  rejection, next-cycle creation, or a checked exact source cycle when copying.
  Reject invalid cycles and collisions. Preserve key name, stored title, class,
  and cycle during copying unless the caller explicitly requests a change.
  Renaming a key does not rename its payload. This does not add tree checkpoints
  or existing-file modification.

## Owner interfaces and loading

Metadata is accessed through the normal interface of its owner. A tree loads
its UserInfo; a directory enumerates/selects keys and loads their objects; future
RNTuples expose their attribute sets. There is no separate top-level metadata
manager or universal map of string keys to strings. Construction builders are
value-building conveniences, not a separate read-entry layer.

Directory enumeration reads descriptors without decoding every payload. It can
still perform directory/index I/O and fail. Key descriptors preserve serialized
name, raw stored title, class label, cycle, and available physical information.
The descriptor does not guarantee a known payload class version or readable
encoding before loading. Names are literal bytes in the identified directory;
navigation and convenience paths cannot guess hierarchy from punctuation.

Default lookup selects the greatest applicable stored cycle. Explicit-cycle
lookup requires that exact cycle, without ROOT GetKey's lower-cycle fallback.
There is no in-memory same-name object overriding disk selection. Handles are
checked against their owning source/directory; foreign handles are errors.
Payload class compatibility is checked during interpretation, not inferred from
the key's name or the requested Rust type.

Key name/title and payload properties remain separate. A key named run_2026 can
contain a TNamed whose fName is internal. Raw key title access does not adopt a
display getter's possible transformation. Known directory semantics are handled
by directory navigation/creation, not by renaming all ordinary payload objects
from their keys.

Loading is explicit and fallible. Once returned, loaded metadata owns or retains
its decoded buffers, schemas, admitted reference contexts, and unavailable
descriptors. Its views perform no hidden source reads and remain valid after the
reader is dropped while the loaded owner is retained. Descriptors for unloaded
objects do not imply an independent ability to load them after source access
ends. Loading UserInfo can require its enclosing tree serialization context;
directory-key isolation is not assumed for nested objects.

## Optional ordered UserInfo

The tree's UserInfo result distinguishes absent from a present list containing
zero links. Read inspection does not allocate a new list into the tree or
normalize absence to empty. Writer clear explicitly restores absence; supplying
an empty builder explicitly creates present-empty UserInfo.

For ordinary supported TList content, each source entry retains its position,
object reference, and per-link add-option bytes. Collection properties, admitted
persistent base/status fields, and source class identity/version remain
available. The list is not a name-keyed map. Equal names can refer to different
objects; two links can also reference the same object with different options.
Aliases remain distinct from equal-valued independent objects.

The common structural interpretation composes record properties, an ordered
sequence of links, byte-valued options, and context-local object references.
Each target reference retains its actual class/schema. It does not require a
new core value variant for each metadata class or a native C++ intrusive list.
The nullable UserInfo pointer is distinct from list-slot nullability.

Normal ROOT TList insertion rejects null objects and readback drops null pointer
results. Therefore froot does not construct nullable TList slots as an ordinary
round-trip capability. Actual supported null fields/references remain null;
absent UserInfo is preserved. An unavailable non-null object is not changed into
a null tag. Non-round-trippable serialized null-link records require an explicit
diagnostic/capability error rather than silently dropping positions or advertising
the nullable-slot semantics of TClonesArray.

Positional access preserves every safely discoverable non-null serialized entry,
including unavailable entries. All-match name lookup and checked unique lookup
use known class naming semantics or a caller's explicit mapping. Multiple links
are multiple matches even when their target is the same object, since positions
and options remain distinct. Required unavailable/unknown naming information
cannot silently become a nonmatch when claiming an exhaustive or unique result.
Callers can inspect positions or choose a supported subset explicitly.

## Dynamic and typed values

Metadata shares source schemas, structural values/buffers, codec selection, and
checked field interpretation with event data. A standalone object is retained
object storage, not an invented event dataset with artificial entry coordinates.
Its record/sequence/reference views use the same interpretation machinery.
Generic typed-view mechanics can be shared without requiring the EventMapping
trait's event-specific carrier for every metadata object.

Convenience views expose actual supported class properties:

| Object | Preserved values and identity |
| --- | --- |
| TNamed | Actual name/title byte strings, source class/version and admitted base properties |
| TObjString | Its string byte payload and base properties; no invented independent TNamed name/title fields |
| Numeric TParameter<T> | Name, exact scalar interpretation, template/class identity and admitted persistent status flags |
| Automatic/custom class | Declared shared schema/values through the same metadata-derived or registered codec path |

The pinned standard parameter dictionary registers Bool_t, Float_t, Double_t,
Int_t, Long_t, and Long64_t. The actual stored class name and resolved member
schema determine interpretation, not a guessed alias spelling or the native
Rust platform's long width. Other classes/specializations use the ordinary
capability rules; the conveniences do not grant every numeric template a verified
dictionary or encoding. Exact future fixture inventories belong to acceptance
checks rather than a blanket all-specializations claim.

Typed access checks class/schema and scalar compatibility. Integers, floats,
bytes, and aliases retain the fidelity required by the compatibility contract.
Numeric widening/narrowing, UTF-8 conversion, defaults, and field renaming are
explicit operations. No C++ virtual getter, merge rule, or streamer callback is
executed to produce a convenience view. A known base view does not replace the
actual runtime class identity or authorize losing derived fields during copying.

Classic TString-based values expose bytes and checked text views. Constraints
depend on the specific output operation: wire byte capacity is distinct from
a C-string-based naming or option interface. In particular, embedded-zero list
options do not survive ordinary ROOT readback unchanged and are rejected on
write. Byte-valued string payloads are not globally restricted to UTF-8 or
silently shortened at zero. Requested names/options are validated where their
operation requires representability; invalid input is rejected rather than
trimmed, normalized, or replaced. RNTuple metadata uses its own UTF-8/naming rules.

## Unavailable content and reference scope

Unsupported interpretation is observable availability information, not a null
logical value or a discarded list link. A safely discoverable unavailable
descriptor retains known class/schema/version information, its reason, and
available source/context location. Missing information remains missing. Typed
access/copying that requires its value returns the capability error.

Unknown framed objects can be isolated only when required bounds and reference
relationships remain sound. Later references can point into skipped bodies;
the engine must preserve/check the relevant class/object maps and retain needed
context bytes or reject that load. A generic byte-count skip alone is not a
guarantee. All required resolution happens during explicit loading; later views
do not seek back into the file to repair missing objects.

When safe isolation is unavailable, reject the affected metadata load with
owner/class/source/stage context. Independent directory keys remain enumerable,
and unrelated safely interpretable objects need not fail merely because another
key is unsupported. Critical directory/tree structure or required dependencies
can still prevent their discovery. No complete UserInfo result is fabricated
when its interpretation cannot be established.

Aliases and runtime target identity are preserved within admitted serialization
contexts. Native pointer addresses are not values. Repeated reads of one key may
share an immutable retained result, but equal objects in independent key payloads
do not acquire a fictitious common identity. Persistent TRef resolution, cyclic
values, and other deferred graph behaviors do not become supported merely
because metadata access uses references.

## Construction and writer attachment

Explicit builders create shared-schema values with source-style output targets,
properties, ordered links/options, and owned object handles. Convenience methods
for standard classes select documented inspectable targets. General builders can
use declared automatic/custom schemas without adding class-specific core shapes.
Adding the same handle twice preserves an alias; constructing two equal values
creates two objects. Foreign builder handles are rejected.

Builder validation and output binding check class/schema capabilities, required
fields, representability, graph/reference scope, and target declarations. Unknown
or unavailable values cannot be smuggled into output as null or copied byte blobs.
Public constructors need not reproduce C++ object ownership flags or placement
allocation; admitted persistent properties are data, not Rust lifetime commands.

The writable owner interface permits setting/replacing/clearing UserInfo while
the file is Open, even after event appends. Accepted metadata is an immutable
owned/retained snapshot, so mutating a caller's builder later cannot alter the
output implicitly. Retained storage is accounted by the writer budget. Clearing
produces absence, while accepting an empty list preserves presence. Finalization
freezes these changes; Failed or terminal writers reject them.

Snapshot binding validates what it can before acceptance, but actual encoding
can still fail during emission/finalization and follows the writer lifecycle.
Recoverable preflight failure does not silently replace previously accepted
metadata. No arbitrary logical schema evolution or unsupported child defaulting
occurs when attaching it.

Directory object writing uses the directory's ordinary writer interface. Key
properties are declared independently of payload properties and the key class
must agree with the encoder's actual output class. Accepted object writes are
immutable values for that key; a later version is an explicit cycle operation,
not silent mutation of an already accepted object. This does not expose a new
read-entry metadata manager.

## Key-cycle policies

Default object writing reserves a new name and rejects duplicates. Explicit
NextCycle chooses the next admissible cycle for that name; ExactCycle supplies a
validated source/intended cycle and rejects an existing same-name/same-cycle
collision. Overflow, invalid values, wrong-directory handles, and conflicting
reservations are errors. Cycle assignment is coordinated by the file writer,
not inferred from object class versions or physical write order.

The directory index retains all emitted cycles. Latest and exact-cycle read
selection use those stored identities. Writing another named-object cycle in a
new staged file does not create a live-readable checkpoint, alter an existing
ROOT file, or imply arbitrary tree snapshots/AutoSave support. All promised
output is published under the ordinary terminal finish contract.

## Semantic copying and preservation

Metadata copying loads and interprets the required values, binds compatible
encoding targets, and serializes new output with fresh framing and reference
bookkeeping. It preserves supported payload class/schema identity, values,
properties, list order/options, and aliases within their declared object context.
For copied keys, the default target preserves name, raw stored title, class and
exact cycle. Caller-provided directory placement, key renaming, cycle policy,
or logical/class conversion is an explicit transformation. Renaming the key
does not rename the payload or change a TNamed field.

The key class always reflects the actual encoded object; an explicit class
conversion cannot retain a stale source class label. Missing encoders, unavailable
required values, invalid target names/options/cycles, and target collisions are
errors. Source timestamps/UUIDs, physical addresses, compression, and exact byte
layout are not the semantic-copy guarantee. Address-bearing or opaque payloads
require a codec capable of producing valid relocated output; readable shape
alone does not imply that capability.

Never automatically omit an unsupported object, flatten aliases, compact list
entries, or substitute defaults. An explicit caller-selected subset can omit
entries, but must retain required referenced targets or fail. Copying independent
key contexts does not infer cross-key aliases from equal bytes or names.
General cross-format conversion, including UserInfo to RNTuple attributes,
requires a declared mapping rather than an automatic universal metadata map.

Copying is not a whole-operation rollback transaction. Check known incompatibility
before target mutation where possible. Failures after target work has begun
follow the writer failure/progress contract; a processed prefix is not a complete
copy and is not blindly retried. Nothing licenses raw-byte relocation of
arbitrary serialized pointer offsets or file addresses.

## Future RNTuple attribute requirements

Attributes remain on their RNTuple owner. Each named attribute set has its own
schema/version and independently stored entries associated with ranges of main
dataset entry coordinates. Its user record can share field-view/mapping mechanics
without pretending to be a TList or acquiring a ROOT class identity.

Preserve the original attribute-entry identity and half-open range
[start, start + length), with checked arithmetic. Zero length is an empty range,
not all events. All-entry iteration includes it; containment/intersection queries
do not return an empty range as covering data. Queries retain original ranges
rather than silently clipping them. Overlapping/duplicate entries are not
coalesced or assigned an implicit last-wins precedence.

Loaded attribute views use retained storage and explicit loading/batching as
appropriate to their size. An index can accelerate queries without erasing
stored entry identity/order. Names, UTF-8, wrapper schemas, supported major/minor
versions, reserved sets, and restrictions such as no ROOT-streamed fields follow
the actual RNTuple format/capability contract. Detailed read/write execution,
range-writing syntax, footer publication, and version coverage remain the
RNTuple decision. This session adds requirements, not initial RNTuple support.

## Representative interface sketches

These names and carriers are illustrative. The prototype will check exact Rust
borrowing, lookup-result shape, and builder syntax. They use normal owner
interfaces rather than a separate metadata entry point.

### Directory descriptors and typed object access

```rust
let directory = file.root_directory();
for key in directory.keys()? {
    inspect_key(key.name_bytes(), key.title_bytes(), key.class_name(), key.cycle());
}

let key = directory.key_exact(b"run_2026", requested_cycle)?;
let object = directory.load_object(&key)?;
let named = object.view_as::<NamedView>()?;
consume(named.name_bytes(), named.title_bytes());
// The key name need not equal named.name_bytes().
```

### Optional UserInfo and visible unavailable entries

```rust
let tree = file.tree_named(b"Events")?;
let Some(info) = tree.load_user_info()? else {
    return handle_absent_user_info();
};
for entry in info.entries() {
    consume_option(entry.option_bytes());
    match entry.object() {
        ObjectAvailability::Available(object) => inspect(object.schema(), object.view()),
        ObjectAvailability::Unavailable(descriptor) => report_unavailable(descriptor),
    }
}
let matching = info.find_all_named(b"run_number")?;
let unique = info.find_unique_named(b"run_number")?;
```

Availability wraps access results; it is not a per-class core Value variant.
An empty present list iterates zero entries. Safely discoverable unsupported
objects retain their position, while unsafe reference isolation makes loading
fail rather than producing a misleading complete result. Name results cannot
claim exhaustive uniqueness when needed naming information is unavailable.

### Aliased construction on the writable tree

```rust
let mut info = UserInfoBuilder::new(standard_targets.tlist());
let shared = info.add_named_object(
    standard_targets.tnamed(), b"source", b"producer description",
)?;
info.push(shared, b"primary")?;
info.push(shared, b"secondary")?;
let snapshot = info.build()?;

writer.tree_mut(tree_handle)?.set_user_info(Some(snapshot))?;
// Setting None clears it; an empty built list supplies present-empty UserInfo.
```

Both links refer to one object with separate options. The target class/version
choices are inspectable. Stored properties remain independent of key names;
the UserInfo list is attached to the tree, not written as a fake file-wide map.

### Explicit object cycles and copying

```rust
writer.directory_mut(output_directory)?.write_object(
    b"run_description", key_title, object_target, &first,
    CyclePolicy::NewName,
)?;
writer.directory_mut(output_directory)?.write_object(
    b"run_description", updated_title, object_target, &second,
    CyclePolicy::NextCycle,
)?;

let source_key = input_directory.key_exact(b"calibration", source_cycle)?;
let source_object = input_directory.load_object(&source_key)?;
writer.directory_mut(output_directory)?.copy_object(
    source_key, &source_object, CopyPolicy::Preserve,
)?;
```

Preserve requests an exact source cycle and descriptor properties and errors on
collision/unsupported required encoding. A caller can explicitly change key
identity or select values; successful copying never means unchecked byte copying.
File completion and path publication still require writer.finish().

## Established source constraints

UserInfo is a nullable TList pointer, so absent and present-empty are distinct.
ROOT's GetUserInfo getter creates the list when absent. TList links preserve
order, per-entry add-options, duplicate names, and admitted context-local pointer
aliases. Normal insertion rejects nulls and normal readback drops null results;
arbitrary nullable list slots are not a round-trip guarantee.

Key name/title/class/cycle belong to the serialized key and can differ from
payload properties. Classic TString values are bytes, not implicitly UTF-8.
TNamed, TObjString, and numeric TParameter specializations have different schemas;
the parameter class identity and persistent status bits carry information.

Framing can establish an unknown object's boundary without establishing safe
reference-preserving graph skipping or relocation. Later references may target
definitions inside a skipped body. RNTuple attributes have linked datasets,
schema versions, and half-open entry ranges rather than a classic TList.

## Completion and follow-on boundaries

The metadata-access contract is resolved. The prototype will validate owner views, snapshot lifetimes,
lookup results, object handles, and cycle/copy syntax. The pipeline decision
accounts for metadata retention and indexes; interoperability gates verify
supported values/aliases, key cycles, byte properties, unsupported errors, and
absent/empty distinctions. The RNTuple decision resolves native attribute
execution/coverage. No production implementation or new fixtures were added.

## Related decisions and evidence

- [Metadata object facts](../research/metadata-object-facts.md).
- [Shared type model](type-model.md).
- [Projected batch access](projected-batch-access.md).
- [Streamer contracts](streamer-codecs.md).
- [New-file writer lifecycle](new-file-writing.md).
- [Compatibility contract](milestone-one-compatibility.md).
- RNTuple execution: [Define the RNTuple milestone and format-specific design boundaries](https://github.com/denehoffman/froot/issues/14).
- Accounting/scheduling: [Choose the bounded-memory TTree reading and writing pipeline](https://github.com/denehoffman/froot/issues/12).
- Ergonomic checks: [Validate batch and streamer ergonomics with a throwaway prototype](https://github.com/denehoffman/froot/issues/13).
