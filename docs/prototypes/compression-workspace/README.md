# Compression workspace — THROWAWAY PROTOTYPE

Question: can the required ROOT compression adapters validate real framing and
integrity while admitting codec workspace into one file-owner budget?

From the repository root:

```sh
rtk proxy direnv exec . python3 docs/prototypes/compression-workspace/run.py
```

Open `compression-prototype.html` by double-clicking for the accounting
walkthrough. It is a pure illustrative model using measured sizes, not an actual
decoder. Its free-play actions and guided scenarios need no server or installation.

The Python driver compiles a pinned ROOT producer/readback executable, exports
real four-block units, runs the standalone Rust probe, independently reads back
Rust zlib output and enlarged/checksummed frames with ROOT, and records locked
dependency features, package licenses, fixture hashes and output. Cargo and the
C/C++ compiler are needed; dependencies may be downloaded on the first run.
The driver clears system-Zstd selection; static native features select the
bundled libraries. The runtime probe executable does not link CERN ROOT.

Artifacts: `observed-run.txt`, `dependency-provenance.json`,
`dependency-features.txt`, `fixture-manifest.json`, and `fixtures/`.
`target/` and `generated/` contain disposable build products and are not captured.

This is not production code or a test suite. Assertions are the runnable
walkthrough's verdict checks. Native callbacks and global Rust allocation
observation are deliberately small, single-threaded prototype instrumentation.
The production reader/writer, metadata/batch model, thread-safe ledger, full
feature/MSRV/platform matrix and performance calibration are not implemented.

The actual decode scope charges source/output capacity, audited miniz reservations,
native allocations including prefix bookkeeping, and represented native context
controls. Caller fixture/oracle production and expected-value comparison storage
are outside that scope. Mutation setup is caller fixture work; decode buffers
are charged for the operation. Controller/driver scaffolding is not a measured
whole-file memory budget. Allocator bin rounding, OS caches and process RSS are
not the accounting metric. Backend changes require a fresh audit.

Captured separately after user review on 2026-10-13. The canonical verdict is
https://github.com/denehoffman/froot/issues/19#issuecomment-6139692647.
Keep only the findings/source audit on development.
