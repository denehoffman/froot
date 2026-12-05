# RNTuple footer additions

ROOT 6.40.04 creates `producer.root` through `RNTupleWriter` and its model
updater. The initial schema contains one integer field. At entry 4 the writer
adds an integer, a Boolean, a two-element fixed array, a string, a vector, an
optional, and a variant. At entry 9 it adds a double and a projection of the
deferred integer. The fixed array starts at physical element 8. The deferred
integer switches between its ordinary and split representations. Its split
representation has a negative first-element marker and stays suppressed until
it becomes active.

The oracle inspects ROOT's descriptor and reads every row. For the variant
before entry 4 it reads the encoded Switch and checks tag and index zero. The
Rust tests exercise the same file and include a range whose only reads are
from PageList metadata. They also cover an in-cluster boundary and the nested
deferred feature flag with checksum-preserving mutations.

Run these commands from the repository development shell.

```sh
python3 tests/fixtures/rntuple_deferred/verify.py --verify
cargo test --locked --offline --no-default-features --test rntuple_deferred
```

Use `--generate` to regenerate the fixture and manifest with pinned ROOT.
ROOT timestamps its blob records, so a regenerated fixture can have a different
checksum even when its schema and values agree.
Use `--check` to verify the fixture checksum without ROOT.
