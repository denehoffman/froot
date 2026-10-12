# THROWAWAY: batch and streamer ergonomics

Question: can the proposed trait interfaces support projected TLorentzVector-style
columns, borrowed typed/dynamic access, explicit owned conversion, incremental
writer ownership, and an external versioned streamer without exposing private
storage or requiring per-event owned objects?

Run from the repository root:

```sh
rtk proxy direnv exec . bash docs/prototypes/batch-streamer-ergonomics/run.sh
```

The command compiles model.rs as a standalone library and walkthrough.rs as a
separate client crate using public interfaces. It uses only the standard library,
writes build artifacts into a private /tmp directory, prints the relevant values,
and cleans up its build artifacts. Open walkthrough.html for an independent
interactive ownership/state illustration. The HTML model is explanatory and
does not execute the Rust program.

These files are prototypes, not crate implementation. The normal Cargo manifest,
source, dependencies, and test suite remain unchanged. The synthetic source schema
uses explicit paths supplied by this demonstration; it does not discover real
ROOT schemas or infer hierarchy from dotted names.

## Evidence and limitations

- Two external EventMapping implementations bind selected fields and borrow
  immutable column storage; views need not borrow temporary bindings/iterators.
- A projected batch remains usable after advancing to another synthetic batch
  and dropping its preparation plan. Columns are shared with Arc; actual decode
  copying, allocation limits, physical dependencies, and retained-output pressure
  are not implemented or proven here.
- Separate external registered factories decode custom versions 1 and 2 with
  opposite toy field order into the same column shapes and encode target version
  2 from either source. Read support for version 1 does not grant write support.
- Writer append preflight rejects absent required columns without poisoning
  subsequent valid append. Consuming finish returns an owned or exclusive borrowed
  target. The bytes prominently identify themselves as PROTOTYPE-NOT-ROOT.
- An encoder that fails after emitting a prefix poisons the writer. Further
  append fails, and terminal finish returns the partial destination with its error.
- An external WriteMapping adapts owned rows through checked row builders.
  `writer.append_rows::<FourVector>(&owned, 1)` emits two demonstration chunks;
  missing fields fail before emission and a later row-mapping failure after an
  emitted chunk poisons the writer. Direct column input remains available.
  Its bind_target method avoids ambiguity with the read mapping's bind method.
- invalid.rs contains compiler experiments for a view outliving its batch and
  mutation through an immutable column slice. It is not part of the runnable demo
  or a test suite.
- The GAT implementation must preserve associated-type lifetime spelling in
  view's signature. Writing its concrete equivalent produced E0195; using
  `&Self::Columns<'a>` and `Self::View<'a>` compiled.

The negative compiler experiments produced E0597 (batch does not live long
enough) and E0594 (cannot assign through a shared reference). They can be repeated
from the repository root:

```sh
rtk proxy direnv exec . rustc --edition=2024 --crate-name ergonomic_model --crate-type lib docs/prototypes/batch-streamer-ergonomics/model.rs -o /tmp/libfroot_ergonomic_model.rlib
rtk proxy direnv exec . rustc --edition=2024 --cfg view_outlives_batch docs/prototypes/batch-streamer-ergonomics/invalid.rs --extern ergonomic_model=/tmp/libfroot_ergonomic_model.rlib -o /tmp/froot_ergonomic_invalid_lifetime
rtk proxy direnv exec . rustc --edition=2024 --cfg mutate_live_slice docs/prototypes/batch-streamer-ergonomics/invalid.rs --extern ergonomic_model=/tmp/libfroot_ergonomic_model.rlib -o /tmp/froot_ergonomic_invalid_mutation
```

Both invalid compilations are expected to fail. Browser policy blocked the local
HTML file URL, so browser rendering/interactions were not verified in this session.

No real ROOT serialization/framing, schema graph, collection layouts, metadata,
derives, byte-source engine, compression, budget controller, publication/durability,
or interoperability claim is supplied. The narrow toy writer emits a prototype
header, big-endian component bodies, and an end marker. Class/version labels
identify intended targets only; those toy bodies are not the ROOT wire format.
The row chunk cap demonstrates subdivision only: it does not implement or prove
byte-budget admission, particularly for variable-length values absent here.

Decision ticket: [Validate batch and streamer ergonomics with a throwaway prototype](https://github.com/denehoffman/froot/issues/13).
Actual pipeline evidence follows separately in [Validate bounded-memory TTree pipeline feasibility with a throwaway prototype](https://github.com/denehoffman/froot/issues/16).
