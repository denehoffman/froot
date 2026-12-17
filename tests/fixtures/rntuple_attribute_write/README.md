# RNTuple attribute output

The Rust integration test generates a fresh file with a retrospective range,
an overlap, and an empty range captured at an earlier EOF. It also writes a
range-only set and an empty set with a UTF-8 name. The ROOT 6.40.04 oracle
reopens all sets by name through the owner and checks each row's original range
and native values. It checks the hidden anchor and footer locations and the
ordinary directory's keys. The producer fixture used by routine reader tests is
in [rntuple_attributes](../rntuple_attributes/README.md).

```sh
direnv exec . python tests/fixtures/rntuple_attribute_write/verify.py --verify
```

Use `--record-layout` when intentionally regenerating the manifest.
