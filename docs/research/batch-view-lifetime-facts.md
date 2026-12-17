# Batch-view lifetime and layout facts

Research date: 2026-10-11. Official Rust 1.98.0 standard-library source was checked for `Iterator`, slice iteration, and `Arc`; language rules come from the official Rust Reference, Book, and Rustonomicon. The project premise is the confirmed [shared type model](../design/type-model.md): immutable access to recursively buffer-backed event arrays, typed and dynamic access to the same values, and explicit owned event materialization. This note supplies facts for the projected-access decision; it does not select APIs or an ownership policy. No implementation or tests were added.

## Ordinary iteration versus lending a reusable reader buffer

Ordinary `Iterator` has one associated `Item` type per implementation and `next(&mut self) -> Option<Self::Item>`. That item type is not parameterized by the lifetime of each particular mutable borrow of `next`. Accordingly, it cannot express “this returned view borrows the iterator's reusable internal buffer until the next mutable call.” The Rustonomicon explicitly explains that ordinary iteration permits holding multiple yielded items simultaneously. [Rust 1.98 Iterator](https://github.com/rust-lang/rust/blob/1.98.0/library/core/src/iter/traits/iterator.rs#L42-L78), [borrow-splitting explanation](https://doc.rust-lang.org/nomicon/borrow-splitting.html).

A concrete lending method can express `next_batch(&mut self) -> BatchView<'_>` with the view lifetime tied to that mutable receiver borrow. A generic lending trait can use a generic associated type such as `Item<'a>` and return that type for `&'a mut self`; the Reference demonstrates this pattern. A GAT is a way to abstract the lifetime-dependent return type, not a requirement for every concrete lending method. This is a deduction from the documented lifetime and associated-type rules. [Reference lending example](https://doc.rust-lang.org/reference/items/associated-items.html#required-where-clauses-on-generic-associated-types), [receiver lifetime elision](https://doc.rust-lang.org/reference/lifetime-elision.html#lifetime-elision-in-functions).

While a lending batch view, or any derived row/field borrow, remains live for later use, another conflicting mutable borrow of that same reader is forbidden. The reader therefore cannot advance and overwrite those borrowed buffers. “Still in lexical scope” is not the exact criterion: Rust can end a borrow after its last use. Dropping or otherwise ending all relevant borrows permits advancement. [Book borrowing rules and last-use example](https://doc.rust-lang.org/book/ch04-02-references-and-borrowing.html).

Ordinary iteration **can** produce `RowView<'batch>` when the iterator borrows a separate immutable batch with lifetime `'batch`. Each row refers to that stable external storage rather than to the current mutable borrow of the row iterator. Rows can remain usable while that iterator advances. Standard slice iteration is the direct analogue: `IntoIterator for &'a [T]` yields `&'a T`. This does not require the rows to be native structs stored contiguously; a row view can carry batch-backed column references and an index. [Rust 1.98 slice iteration](https://github.com/rust-lang/rust/blob/1.98.0/library/core/src/slice/iter.rs#L18-L25), [Rustonomicon shared-reference iteration](https://doc.rust-lang.org/nomicon/borrow-splitting.html).

| Storage relationship | What may remain live while advancing? |
| --- | --- |
| Reader lends its reusable buffers through a mutable receiver borrow | The reader cannot advance while a view requiring that borrow will still be used |
| Reader returns independently owned immutable batch storage | That batch can remain owned while the reader advances; views borrow the retained batch |
| Row iterator borrows externally retained immutable batch storage | Multiple row views can remain live while the row iterator advances |

The independently owned case assumes the returned batch really owns/retains every buffer it exposes and does not borrow reusable reader storage. Naming a result “owned” without meeting that condition would not establish these semantics.

## Arc retention and its limits

`Arc` gives multiple owners of the same allocation; cloning an `Arc` increments its count rather than cloning the stored value. The allocation remains alive until its strong owners disappear. `Arc<T>` supports cross-thread sharing when `T` meets the documented `Send`/`Sync` requirements; it does not make a non-thread-safe value thread-safe or automatically remove interior mutability. [Rust 1.98 Arc ownership and mutability](https://github.com/rust-lang/rust/blob/1.98.0/library/alloc/src/sync.rs#L78-L101), [thread-safety bounds](https://github.com/rust-lang/rust/blob/1.98.0/library/alloc/src/sync.rs#L119-L139).

Inference: an immutable, Arc-backed batch can retain decoded buffers independently of reader advancement. A lightweight owning handle may retain the allocation while accessors lend references from that handle. However, `Arc` does not make a reference `'static`, and an ordinary iterator owning an `Arc` still cannot yield references tied to each borrow of its own storage as though they had an independent external lifetime. Returned items must either borrow storage whose lifetime is already external to the iterator borrow, or retain ownership themselves.

Retaining an owning handle keeps the referenced storage alive; a tiny view can therefore retain a larger buffer allocation. Reference counting removes payload-copy requirements from ownership sharing, but does not guarantee a bounded number of retained batches or universally allocation-free batch production. Reader pooling, backpressure, accounting, and copy-versus-retain policy are later design decisions.

## Typed column views are not native struct slices

In the confirmed model, records have child columns. For example, separate `x` and `y` buffers contain `[x0,x1,...]` and `[y0,y1,...]`, whereas an array of native two-field structs contains each record's fields within the corresponding struct element. Those are different physical organizations even if they describe equal logical records.

A Rust slice of `UserStruct` needs actual, valid, aligned, contiguous `UserStruct` values. A slice cannot assemble each element from unrelated allocations. Default Rust struct representation does not guarantee source field order; `repr(C)` specifies native field layout and padding, but does not turn separate columns into an interleaved record allocation or establish compatibility with a file's serialization. [Rust layout guarantees](https://doc.rust-lang.org/reference/type-layout.html#the-rust-representation), [C struct layout](https://doc.rust-lang.org/reference/type-layout.html#reprc-structs), [slice validity](https://doc.rust-lang.org/std/slice/fn.from_raw_parts.html#safety).

Thus a typed record **view** can select fields from shared column buffers without generally being `&[UserStruct]`. Producing native owned structs is a separate materialization operation. A special representation could support a native struct slice only after proving its layout, validity, alignment, contiguity, and lifetime conditions; it is not the general consequence of schema compatibility.

## No-allocation views versus zero-copy decoding

Creating a view from already-decoded buffers can be a lightweight operation using references/indices without allocating a new payload or copying all events. Reading a scalar through that view may still copy that scalar into a register; “no payload materialization” does not mean that literally no bits move.

That view property makes no claim about producing the decoded buffers. The project's separation of logical shapes, source schemas, and physical encodings allows decoders to populate common arrays. Codec work, buffer creation, field mapping, and native event materialization are distinct from borrowing an existing array. A zero-allocation view over decoded memory therefore does not establish zero-copy interpretation of serialized file bytes. [Confirmed type-model principles](../design/type-model.md#confirmed-principles).

Human choices remain: independently retained batches versus lending reader buffers (or distinct capabilities for both); row-view ownership; whether retention pins whole buffers; threading requirements; explicit materialization behavior; and the exact scope of any no-allocation or zero-copy claim.

## Compile-only checks of the two-stage mapping shape

The project dev shell reports `rustc 1.98.1 (48a229cea 2026-09-01)`. On 2026-10-11 the following conceptual shape compiled successfully with edition 2024; the full temporary probe is `/tmp/froot_column_mapping_probe.rs`:

```rust
trait EventMapping {
    type Binding;
    type Columns<'batch>;
    type View<'batch>;

    fn bind(schema: &Schema, projection: &mut Projection) -> Result<Self::Binding>;
    fn bind_batch<'batch>(
        binding: &Self::Binding,
        batch: &'batch EventBatch,
    ) -> Result<Self::Columns<'batch>>;
    fn view<'batch>(columns: &Self::Columns<'batch>, row: usize) -> Self::View<'batch>;
}
```

The positive probe defines batch-owned primitive storage, a `Columns<'batch>` wrapper holding a copied `&'batch [f64]`, and a `View<'batch>` holding both a reference into that slice and a copied scalar. It also compiles a generic ordinary row iterator owning `M::Columns<'batch>` and yielding `M::View<'batch>`. Two views remain live across successive iterator calls and after dropping that iterator. A separate function returns a view after its local binding and local column wrapper are gone, because the underlying batch remains borrowed. No `where Self: 'batch` or receiver-borrow outlives bound is required for these methods.

Command, run with `/tmp` as working directory:

```sh
rtk proxy direnv exec /home/dene/research/froot rustc --edition=2024 /tmp/froot_column_mapping_probe.rs -o /tmp/froot_column_mapping_probe
```

An intentionally invalid probe `/tmp/froot_column_mapping_bad_probe.rs` was compiled using the same command structure. It produced two expected lifetime errors: `bind_batch` could not return `'batch` slice storage borrowed from the short-lived binding parameter; `view` could not return a `'batch` reference to scalar metadata owned by the short-lived `Columns` wrapper. Copying the wrapper's stored batch slice reference and borrowing the actual batch element works; borrowing the wrapper's own field storage does not. An earlier direct-row-mapping probe at `/tmp/froot_event_mapping_probe.rs` likewise compiled, and `/tmp/froot_event_mapping_bad_probe.rs` rejected a returned reference into temporary binding storage.

These probes were **compile-only**; their functions were not executed. They establish the Rust lifetime/associated-type shape, not correctness of field resolution, decoding, offsets, bounds, conversion rules, reference resolution, or memory accounting. The successful iterator uses a row count matching the primitive column; a real constructor must validate every required column and establish the corresponding row extent before relying on that invariant. Public arbitrary indexing must check bounds. The trait's `row: usize` parameter alone does not encode proof that an index is valid or prohibit a user implementation from panicking.

Additional implication: temporary `Columns` cannot own newly allocated conversion buffers and then lend references into those buffers as though they belonged to the original batch lifetime. Such storage must have an appropriately retained owner, or the view/ownership design must express its different lifetime. These compile results do not require native struct materialization or copying column payloads.
