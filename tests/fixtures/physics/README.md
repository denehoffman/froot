# Standalone physics object qualification

Ticket [#26](https://github.com/denehoffman/froot/issues/26) reads standalone
root-directory TLorentzVector 4 and TVector3 3 objects into shared immutable
Record values. Runtime framing, catalog interpretation and value decoding are
Rust. ROOT is only the pinned development producer/readback oracle.

`producer.cxx` creates an uncompressed finalized small ROOT 6.40.04 file and
independently reopens it without recovery. It verifies every coordinate, energy,
unique ID and negative-zero sign, and inventories physical keys and the actual
StreamerInfo records. `manifest.json` pins the file hash, sizes, toolchain,
environment, source revision, values, class versions/checksums and qualified
member/base declarations. No ROOT-decoded payload is an input to the runtime.

```sh
direnv exec . python3 tests/fixtures/physics/generate.py
direnv exec . python3 tests/fixtures/physics/generate.py --verify
python3 tests/fixtures/physics/generate.py --check
```

Generation replaces the fixture/manifest. Verification only reads the committed
file, rechecks ROOT values/catalog and compares its hash. Hash checks need no ROOT.

The producer representation is independently inspectable:

- TLorentzVector has a counted version-4 envelope containing an uncounted
  TObject version-1 base, a counted TVector3 version-3 member, and an f64 energy.
- TVector3 has a counted version-3 envelope containing an uncounted TObject
  version-1 base and three f64 coordinates. Each TObject base stores a u32 unique
  ID and u32 persisted bits. Persistent-reference bits are outside this slice.
- The file carries StreamerInfo for TLorentzVector and TVector3. It has no
  TObject StreamerInfo record. Base version/checksum evidence is retained from
  TStreamerBase; that checksum aliases `fMaxIndex[1]` in the admitted metadata.
  Standard base framing knowledge is marked separately from catalog records.

Pinned ROOT tag `v6-40-04`, commit
`1211eda93010f26710eafd527d1e66921bffdf8e`:

- [TLorentzVector::Streamer](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/math/physics/src/TLorentzVector.cxx)
  and [TVector3::Streamer](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/math/physics/src/TVector3.cxx)
  use class-buffer streaming for the admitted versions; historical bodies differ.
- [TStreamerElement](https://github.com/root-project/root/blob/1211eda93010f26710eafd527d1e66921bffdf8e/core/meta/src/TStreamerElement.cxx)
  establishes base-version/checksum metadata storage. The shared metadata framing
  evidence is also recorded in the [writer qualification](../ttree_write/README.md).

Routine `tests/physics.rs` uses the public object/registry/context/builder seams
approved for this ticket. Traceable mutations change only producer payload
framing: outer count/version, nested count/version, base version and persistent
reference bits. Malformed variants are not required to survive ROOT readback.
Tests cover retained source/logical schemas, explicit base fields, nested version
selection, external non-Send codecs, frozen registration, conflict/override and
foreign-plan rejection, bounded workspace, checked output publication, manual
Rust views, owner pressure/retry and original source failures without hidden I/O.

This profile admits uncompressed TList 5 / TStreamerInfo 10 / TObjArray 3 catalog
metadata with TStreamerElement 4 and Base 3 / Object 2 / BasicType 2 elements.
The event slice extends this bootstrap with standard pointer/STL declaration
and raw schema-rule metadata; it does not add their payload codecs. Other
required bootstrap structures return Unsupported. There is no claim of
automatic arbitrary-class interpretation, historical physics versions,
memberwise/split physics, compression, references, object writing, nested
directory object loading, parallel execution or the full TTree milestone.
