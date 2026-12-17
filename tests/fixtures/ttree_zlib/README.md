# Budgeted ROOT zlib qualification

Pinned ROOT 6.40.04 produces `events.root` with compressed TTree and
StreamerInfo keys, a standalone physics key, and scalar and object baskets.
The second scalar basket has more than 16 MiB of logical data. A `ZL` block
boundary falls inside a four-byte entry. The producer also writes an empty
tree with compressed metadata and zero baskets, plus a compressed tree with
auxiliary metadata for testing error locations. The verifier records exact key
extents, block lengths, basket entry ranges, and mutation positions.

ROOT independently reopens fresh Rust scalar, object-branch, empty-tree and
standalone-object output. The scalar output includes a raw fallback basket.
The object-branch output has a block boundary inside the offset table. ROOT's
reported stored and decoded basket totals are checked against physical framing.
Python checks each declared zlib stream and block extent separately. The
manifest records the actual Cargo runtime, test-oracle, and raw-only feature
graphs. The raw-only build still uses xxhash-rust for RNTuple checksums.

The verifier also writes the multi-block object branch with two compression
workers. Pinned ROOT opens the fresh file and checks the basket and entries.
The manifest records its worker limits and fingerprint. The sequential and
parallel runs produce identical bytes for this fixture.

This fixture exercises `zlib` without the optional `libdeflate` accelerator.
It uses the audited `miniz_oxide` 0.9.1 states used by the flate2 1.1.10
miniz backend. Direct state construction keeps Cargo feature unification
from replacing the qualified backend when another dependency enables a
different flate2 backend. A Rust test verifies interoperability in both
directions against the pinned flate2 profile. The adapter reserves 256 KiB
before creating the decoder and 1 MiB before creating the encoder, with the
guard held until state destruction. Compressed source and decoded output,
basket buffers and writer metadata staging charge the same file owner.
See the [workspace audit](../../../docs/research/compression-workspace-audit.md)
and [accelerated writer checks](../codec_profiles/README.md#bundled-backends-and-guards).

```sh
cargo test --locked --test ttree_zlib
cargo test --locked --no-default-features --test ttree_zlib
python3 tests/fixtures/ttree_zlib/verify.py --check
direnv exec . python3 tests/fixtures/ttree_zlib/verify.py --verify
```

Use `--generate` to replace the pinned producer and manifest. Use
`--record-layout` to verify the committed input and refresh the manifest.
