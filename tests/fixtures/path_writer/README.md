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

## Verify schema-based TTree skims

Run the path-writer tests with `FROOT_SKIM_OUTPUT` set to a scratch directory
to retain the populated and empty skims. Then run the independent readback
with the ROOT executable from the pinned environment.

```sh
skim_dir=$(mktemp -d)
FROOT_SKIM_OUTPUT="$skim_dir" cargo test --locked --test path_writer
root -l -b -q "tests/fixtures/path_writer/verify_skim.C(\"$skim_dir\")"
root -l -b -q "tests/fixtures/path_writer/verify_mixed.C(\"$skim_dir\")"
root -l -b -q "tests/fixtures/path_writer/verify_rntuple_skim.C(\"$skim_dir\")"
root -l -b -q "tests/fixtures/path_writer/verify_directory.C(\"$skim_dir/directory-skim.root\")"
root -l -b -q "tests/fixtures/path_writer/verify_objects.C(\"$skim_dir/typed-objects.root\")"
```
