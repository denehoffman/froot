# Multiple datasets, directories, and key cycles

`producer.root` was created by ROOT 6.40.04. It contains a root directory
object, a nested directory with a second object of the same name, an empty
directory, and three cycles of one tree. The initial and latest cycles have
different rows. The fixture uses a reproducible internal filename.

The Rust test emits raw and zlib output with the same structure and data. The
Rust output uses explicit cycles 1 and 7, next cycle 8, and cycle 32767 for a
separate empty tree. The C++ readback opens fresh output through pinned ROOT,
checks exact and latest lookups, and compares every stored row and string byte.
It checks finalized directory inventories, physical key headers, parent offsets,
file extent, and the shared StreamerInfo list. `manifest.json` records the source
and output hashes and key properties.

ROOT uses 9999 as its latest-cycle selector and its `name;cycle` parser rejects
32767. Numeric key lookup and direct key inspection verify that the highest
stored cycle is preserved. [ROOT cycle parsing](https://root.cern.ch/doc/v640/TDirectory_8cxx_source.html#l01316)

```sh
python3 tests/fixtures/multi_file_writer/verify.py --check
direnv exec . python3 tests/fixtures/multi_file_writer/verify.py --verify
```

Use `--generate` in the pinned environment to regenerate the fixture and record
fresh output hashes.

`--verify` also reopens the bounded writer workloads through ROOT. These cover
scalar and string appends under the owner limit, independently shortened
counted baskets, and explicit tree and standalone object flushes.
