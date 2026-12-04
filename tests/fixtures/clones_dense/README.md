# Dense objectwise TClonesArray qualification

Ticket [#30](https://github.com/denehoffman/froot/issues/30) reads TClonesArray 4
through shared Record/Sequence/Bytes structures. Pinned ROOT 6.40.04 generates
and independently reopens `dense.root`; Rust performs all runtime parsing.

The source writes standalone arrays and unsplit TBranchObject event fields for
TLorentzVector 4 and TVector3 3, using TObject 1 bases. Actual array bypass is
disabled. Event lengths `[0,3,1,5,0,2,4,1,0]` cross three persisted baskets;
Rust reads several partitions independent of basket boundaries. Names alternate
between `empty-dense` and bytes `64656e73652dff2d6e616d65`. Array IDs, complete
persisted status bits, lower bound, element IDs, all coordinates and serialized
order are checked independently with ROOT. A fixture-only subclass sets the
protected lower-bound property after ordinary insertion, because TClonesArray's
placement API rejects negative indices. ROOT readback confirms lower bound -3.
Original capacity 100 is deliberately separate from stored extent; it is not
presented as a logical value.

The manifest pins producer/build/environment, file hash/size, actual key and
basket positions, layout versions, literal expected length inventory and value
formula. Runtime collection bodies consist of counted version-4 framing,
uncounted TObject 1, ROOT strings for name and `class;version`, signed extent
and lower bound, then a presence byte and independently streamed object for each
dense slot. Framing and class versions are checked again for every event/item.
The source investigation is in `docs/research/tclonesarray-type-model.md`.

```sh
direnv exec . python3 tests/fixtures/clones_dense/generate.py
direnv exec . python3 tests/fixtures/clones_dense/generate.py --verify
python3 tests/fixtures/clones_dense/generate.py --check
```

Routine Rust tests and hash checks require no ROOT. Tests observe public
standalone/TTree owners, retained views, decoder factories and sequence builders,
byte sources and budgets. They cover native bulk/row agreement, foreign handles,
pressure and explicit retry, retained ownership, and a non-Send external element
decoder omitting a required value. The latter must fail before another element
runs, release unpublished allocations and preserve independent valid values.
Explicit collection replacements take precedence over the built-in header
probe; a registered replacement can impose its own preparation requirements.

Manifest mutations are applied to committed producer bytes: a bypass bit on an
objectwise layout, sparse
presence, invalid presence/count, a missing contained version and an unexpected
nested physics version. A later event-6 sparse mutation demonstrates that failed
batch construction preserves earlier published batches and exact event context.
Changing only a presence byte to zero without removing its payload now fails
as Malformed, rather than as an unsupported sparse collection. Valid sparse
values are qualified in the [sparse corpus](../clones_sparse/README.md). The
[memberwise corpus](../clones_memberwise/README.md) contains real bypass layouts.
Mutation offsets are derived from actual key/basket framing and strings by the
generator; malformed variants are not required to pass ROOT readback.

This slice qualifies dense objectwise physics elements and general records of
primitive fields. This dense corpus does not itself qualify sparse Optional slots, memberwise/split
transport, nested variable element growth, arbitrary automatic classes, aliases,
persistent references, historical versions, compression, collection writing,
or inference of a contained type when no serialized header is available.
