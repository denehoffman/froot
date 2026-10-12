# Batch and streamer ergonomics — prototype review

Decision ticket: [Validate batch and streamer ergonomics with a throwaway prototype](https://github.com/denehoffman/froot/issues/13).

The user confirmed the shared understanding and approved capture, commits, and
one push of both branches on 2026-10-12. The canonical decision is the
[resolution comment](https://github.com/denehoffman/froot/issues/13#issuecomment-6128256074).
The [primary-source prototype capture](https://github.com/denehoffman/froot/tree/2e8d2a3c8c00aad3fcda059d10ef8a1ab98bf6cd/docs/prototypes/batch-streamer-ergonomics)
lives on `codex/prototype-batch-streamer-ergonomics`; development keeps these
findings only. An ignored local copy remains in
`docs/prototypes/batch-streamer-ergonomics/`. The narrow ignore exception is
confined to the prototype branch. No production source, Cargo configuration,
dependencies, or tests were changed.

## Question and evidence

The prototype asks whether external Rust implementations can use the proposed
batch mapping and codec interfaces without private storage access or mandatory
owned per-event materialization. model.rs is compiled as an independent library;
walkthrough.rs is compiled as a separate client using only its public interface.

The library/client compiled and ran with Rust 1.98.1 on 2026-10-12. The inline
HTML script passed a syntax check; its pure retention/retry and writer-failure
transitions were exercised separately in Node without rendering browser UI.

The runnable walkthrough demonstrates:

- explicit source-field paths and an energy-only projection; a literal dotted
  name is distinct from an invented two-segment hierarchy;
- typed borrowed energy/four-vector views and dynamic native column slices over
  the same retained storage;
- a view surviving temporary mapping-binding/row-iterator destruction and
  preparation-plan destruction, while continuing to borrow its batch;
- an earlier batch remaining usable beside a later synthetic batch, with their
  separate dataset entry ranges;
- contextual rejection of a foreign-plan binding and missing required writer
  input, with the latter leaving the writer usable for valid appends;
- explicit owned conversion and an external writer-input mapping feeding common
  checked row builders in two demonstration chunks;
- rejection of missing mapped fields before emission without poisoning the writer,
  and Failed state after a later row-mapping error following an emitted chunk;
- successive appends, consuming finish, and return of owned or exclusive borrowed
  destinations; an encoding failure after a prefix stops further append and
  returns the partial destination on failed terminal finish;
- separate registered external read/write factories: custom versions 1 and 2
  use opposite toy field order but produce common columns, while an independent
  encoder supports only version 2; duplicates and unsupported versions fail.

Compiler experiments reject a view outliving its batch with E0597 and mutation
through its shared slice with E0594. The GAT trait compiled, but substituting
concrete types into one implementation's view signature produced E0195; spelling
the associated types as `Self::Columns<'a>` and `Self::View<'a>` compiled. Document
that implementation pattern and consider derives for repetitive mapping code.

The self-contained walkthrough.html provides independent JavaScript scenarios
for projected input, retained-output pressure/retry, incremental writing, and
failure after mutation. It does not execute Rust. Its byte accounting is explicitly
illustrative. Browser policy blocked its local file URL, so visual/interaction
verification was unavailable; source/script checks are separate evidence.

## What remains unproven

Synthetic schemas contain explicit paths, not discovery of real ROOT graphs.
Only narrow primitive columns and TLorentzVector-style source-member paths are
exercised. There is no collection/reference/metadata implementation, derive,
compression, actual ByteSource reader, or full production error interface.

Serialized bytes are prominently marked PROTOTYPE-NOT-ROOT. Intended class/version
labels do not make toy bodies compatible with ROOT. Destination flush/finish is
not actual ROOT finalization or filesystem publication/durability evidence.
Allocation accounting, physical dependencies, copies, retry/backpressure, and
parallel scheduling are not proven by this interface demo or its HTML model.
The separate [pipeline feasibility prototype](https://github.com/denehoffman/froot/issues/16)
supplies actual accounting/scheduling and representative ROOT finalization evidence.
Performance remains subject to the accepted calibration plan.

## Validated ergonomic findings

The explicit schema/projection binding plus borrowed typed/dynamic batch path is
expressible across a real crate interface. Keep the ownership contracts, and use
small conveniences/derives to reduce implementation boilerplate without changing
source interpretation or requiring owned objects.

Keep an explicit writer-input mapping trait to adapt user-owned rows to required
target inputs through common checked builders. Direct borrowed-column input
remains available. The external prototype implementation now uses:

```rust
writer.append(&complete_batch)?;
writer.append_rows::<FourVector>(&owned_rows, 1)?;
```

The extra argument is a demonstration row cap, not a frozen production interface
or hard byte bound. The production pipeline must admit/chunk actual storage and
variable-length values through its budget. Binding occurs once per append_rows
call, not per row; future conveniences can retain prepared bindings explicitly.

The demonstrated trait shape is:

```rust
pub trait WriteMapping {
    type Row;
    type Binding;

    fn bind_target(target: &Schema) -> Result<Self::Binding>;
    fn append_row(
        binding: &Self::Binding,
        row: &Self::Row,
        output: &mut RowBuilder<'_>,
    ) -> Result<()>;
}
```

The mapping names/checks actual target fields and appends logical values. It
does not choose physical byte order or class versions; those remain the encoder
plan's responsibility. Common builders reject foreign fields, wrong primitive
types, duplicate assignments, and missing required values rather than supplying
defaults. Missing values are checked before emitting the current chunk. A later
mapping/encoding failure after an earlier chunk changed output poisons that call's
writer; it does not grant whole-call retry. No input borrow survives return.

Using bind_target for the writer avoids ambiguity when one external marker type
implements both EventMapping and WriteMapping. Optional derives/conveniences
can reduce boilerplate while preserving this separation. Exact names/helper
carriers and support for additional logical shapes remain implementation design;
this narrow prototype establishes cross-crate expressibility and observed behavior.
