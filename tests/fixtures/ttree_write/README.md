# i32 writer qualification

Ticket [#25](https://github.com/denehoffman/froot/issues/25) writes a new file
containing one fixed-schema uncompressed i32 TTree. The runtime is entirely Rust;
ROOT 6.40.04 is a development oracle.

## Declaration provenance

`metadata.cxx` reopens the committed producer-backed
[`ttree_i32/events.root`](../ttree_i32/README.md) and exports its built-in class
declarations to `src/writer/builtin_metadata.rs`. The table records class and
member names, versions/checksums, types, array/count dependencies and base/STL
declaration properties. It contains no serialized object templates, producer
positions, ROOT-decoded event input or replayed file prefixes. It is not a
merged prototype. Runtime `writer/metadata.rs` encodes the declared structures
using the Rust framing/byte-count/string/object-reference writer.

`metadata-manifest.json` pins the ROOT version/prefix/features/compiler,
reference binary hash, declaration-table hash and source revision. Updating the
declarations requires regeneration and independent review of this evidence.

```sh
rtk proxy direnv exec . python3 tests/fixtures/ttree_write/metadata.py
rtk proxy direnv exec . python3 tests/fixtures/ttree_write/metadata.py --verify
rtk proxy python3 tests/fixtures/ttree_write/metadata.py --check
```

Only generation replaces source/manifest files. `--verify` compares newly
exported and formatted declarations without modifying tracked files. `--check`
verifies hashes with Python only, without ROOT, C++ or Rust tooling.

## Independent output readback

`examples/write_i32.rs` creates fresh output with the public Rust writer. Five
profiles cover empty trees, multiple baskets/final partial baskets, index growth
beyond ROOT's usual ten-slot initial persisted capacity, explicit flushes, and
extended literal names including a non-UTF-8 byte. Values repeat the independently
specified i32 corpus, including both integer bounds. No ROOT process produces
the output data or file framing.

`verify.cxx` independently reopens each output without recovery and verifies
every value, tree/branch/leaf metadata, basket seek/size/entry arrays and totals,
directory key inventory, required class declarations, logical/physical EOF and
free-tail bookkeeping using ROOT's TKey/TFree parsers. ROOT READ mode does not
populate its mutable free-list container; the verifier does not open UPDATE or
alter the output. The fresh outputs are temporary and never serve as input
templates. `output-manifest.json` records exact output hashes/configurations and
the verifier/toolchain environment. No throughput or MSRV claim follows.

```sh
rtk proxy direnv exec . python3 tests/fixtures/ttree_write/verify.py
rtk proxy direnv exec . python3 tests/fixtures/ttree_write/verify.py --verify
```

The first command refreshes the output manifest only after all ROOT checks pass.
The second performs fresh generation/readback and checks the recorded hashes.
The narrow profile uses fixed timestamps and nil UUIDs for reproducibility;
it admits no reference graph or process-ID transport.

Routine `tests/ttree_write.rs` uses public owned/borrowed destinations, public
writer lifecycle/accounting/target schema, and the public ROOT reader. It covers
released input borrows, empty/partial trees, explicit flush, resource preflight,
terminal partial writes/seek/flush failures, destination return on constructor,
finish and abort outcomes, original causes, retained target diagnostics, and
Drop without finalization. No private writer helper is a test seam.

## Source evidence

Pinned ROOT tag `v6-40-04`, commit
`1211eda93010f26710eafd527d1e66921bffdf8e`:

- [TStreamerInfo](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/io/io/src/TStreamerInfo.cxx)
  and [TStreamerElement](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/core/meta/src/TStreamerElement.cxx)
  define versioned declaration framing and element/base/counter fields.
- [TList](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/core/cont/src/TList.cxx)
  defines the class-info list and per-element options.
- [TFile](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/io/io/src/TFile.cxx),
  [TDirectoryFile](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/io/io/src/TDirectoryFile.cxx),
  and [TFree](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/io/io/src/TFree.cxx)
  establish header, directory, free-record and finalization bookkeeping.
- Basket/branch/tree framing evidence and class versions are also documented in
  the [i32 producer corpus](../ttree_i32/README.md).

This qualifies only the declared small-file scalar profile. Built-in class
declarations for pointer targets do not claim those payload codecs are delivered.
Compression, other value types, multiple datasets/directories, path publication,
durability and the complete TTree release gate remain later work.
