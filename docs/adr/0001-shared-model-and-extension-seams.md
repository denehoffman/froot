---
status: accepted
---

# Share validated structures and expose source, mapping, and codec seams

Froot starts as one crate with concrete validated schemas, immutable structural
values/batches, and checked construction, while public source, typed/value
mapping, writer-input, and separate decoder/encoder interfaces permit external
implementations. TTree and RNTuple translate their distinct physical structures
through private format/execution interfaces; this keeps class/version changes
and user views extensible without committing the public interface to a generic
backend framework or exposing private storage and scheduling. A future proc-macro
crate generates the same manually usable interfaces, after working correctness
and performance establish the core.

One opened file reader or file writer owns a shared accounting scope across its
datasets and metadata; retained storage keeps its charge alive after the reader
is dropped. This provides one meaningful owner limit rather than multiplying
implicit dataset budgets.

Accepted after user review on 2026-10-12. See the
[architecture contracts](../design/module-interfaces.md) and the canonical
[Choose crate module boundaries and public extension seams](https://github.com/denehoffman/froot/issues/15#issuecomment-6134555431).
