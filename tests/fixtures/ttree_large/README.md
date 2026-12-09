# Mixed-width ROOT positions

ROOT 6.40.04 writes a scalar basket and directory below the large-file boundary.
The producer moves the terminal free segment to 4 GiB plus 4096 bytes, then
writes the second basket and another directory. ROOT reopens the sparse file
and verifies the inventory, key versions, positions, and both event values.

The Rust workload uses the regular coordinated writer and copies zero-filled
`TObjString` values to move its output positions across the boundary. Its
test destination maps only the verified zero payloads to file holes. ROOT
independently reads the writer's trees, directories, and both key widths.
The same file contains an RNTuple with a narrow header, sealed pages on
both sides of 4 GiB, and a wide footer and anchor key.

Routine Rust tests use the compact prefix and suffix of the source file with a
virtual zero-filled gap. The compact fixture zeroes ROOT's unused large
directory-index padding. The original sparse ROOT and froot files are
generated on demand and discarded after verification.

```sh
python3 tests/fixtures/ttree_large/verify.py --check
direnv exec . python3 tests/fixtures/ttree_large/verify.py --verify
```

Use `--record-layout` to regenerate the compact source and manifest.
