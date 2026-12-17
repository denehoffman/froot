# Path writer qualification

The Rust integration test generates two fresh uncompressed ROOT files through
`PathWriter`. The no-clobber case synchronizes the file and publishes
`created.root` with six entries. The replacement case synchronizes the file,
publishes `replacement.root` over an existing file, and synchronizes the
directory. Its tree contains nineteen entries. A third case cancels during
publication and keeps `cancelled_after_publish.root` with three entries.
Its directory synchronization is unconfirmed. Each output contains the scalar
`events` tree and its `value.I` branch.

`verify.py --verify` generates all three files and opens them with pinned ROOT
6.40.04. It reuses the independent
[TTree writer oracle](../ttree_write/verify.cxx) to check the finalized extent,
free tail, StreamerInfo, directory keys, basket bookkeeping, and every entry.
The manifest records the byte sizes and SHA-256 hashes of those outputs.

```bash
python3 tests/fixtures/path_writer/verify.py --check
direnv exec . python3 tests/fixtures/path_writer/verify.py --verify
direnv exec . python3 tests/fixtures/path_writer/verify.py --generate
```

`--check` regenerates the output with Rust and checks the manifest without
ROOT. `--generate` updates the manifest after the pinned ROOT oracle passes.
The Linux Rust suite also runs filesystem race and error injection tests.

## Verify skims and object output

The standard `--verify` command runs all nine ROOT readback macros. Run
just these checks from the repository root in the pinned shell with

```sh
python3 -B tests/fixtures/path_writer/verify.py --skims
```

This creates fresh TTree, RNTuple, directory, histogram and historical
outputs in temporary storage. The mixed-tree checks also compare
UserInfo pointer identity and options. The [histogram checks](../histogram/README.md)
compare historical files with fresh copies. The [plot checks](../plots/README.md)
cover labeled axes, profiles and graphs. To keep the skims and historical
copies for inspection, set `FROOT_SKIM_OUTPUT` to an existing scratch directory
and run `cargo test --locked --test path_writer --test histogram --test plots` directly.
