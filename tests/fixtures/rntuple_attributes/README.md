# Linked RNTuple attributes

ROOT 6.40.04 creates `events` with four linked schema-1.0 attribute sets using
`RNTupleWriter::Append` and `CreateAttributeSet`. The sets include repeated,
overlapping, and empty half-open ranges, native integers and strings, vectors,
optionals, a range-only set, and a zero-row set with a UTF-8 name.

The oracle reopens the ordinary `events` key and opens each set through its
owner. It checks every range and value using the original attribute row ID.
The manifest pins the producer bytes and records the oracle's set and row order.

```sh
direnv exec . python tests/fixtures/rntuple_attributes/verify.py --generate
direnv exec . python tests/fixtures/rntuple_attributes/verify.py --verify
python tests/fixtures/rntuple_attributes/verify.py --check
```
