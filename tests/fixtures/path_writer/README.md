# Path writer qualification

The Rust integration test generates two fresh uncompressed ROOT files through
`PathWriter`. The no-clobber case synchronizes the file and publishes
`created.root` with six entries. The replacement case synchronizes the file,
publishes `replacement.root` over an existing file, and synchronizes the
directory. Its tree contains nineteen entries. Both files contain the scalar
`events` tree and its `value.I` branch with three entries per full basket.

`verify.py --verify` runs the integration test and opens both published files
using pinned ROOT 6.40.04. It reuses the independent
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
The filesystem race and error injection tests run separately in the Rust
suite on Linux.
