# Changelog

## 0.1.0 (unreleased)

First release of froot, a Rust library for reading and writing CERN ROOT files
without a ROOT installation.

### Reading and writing

- Open local files, browse directories and key cycles, and write multiple
  datasets and named objects to a new file.
- Iterate over TTree branches and RNTuple fields as values, rows or batches.
  Read TTree values on demand with `lazy_rows()` and flatten counted arrays
  with `group()`. Follow per-candidate indices into other collections.
- Skim events using the input schema or declare a new output schema. Copy
  supported TTree `UserInfo` explicitly and remap linked RNTuple attributes
  when filtering.
- Read and write histograms, profiles, graphs and selected physics objects.
  Inspect class metadata and register codecs for custom stored layouts.
- Read and write uncompressed data or use zlib, LZ4, Zstandard or XZ.
  The default features require a C toolchain. Rust 1.88 is the minimum
  supported compiler.

### Compatibility

The [specialist reference](docs/book/reference/README.md#compatibility-and-evidence)
describes the supported layouts. Support for a ROOT file version does not
guarantee support for every class it contains. In particular, arbitrary C++
streamers, some split classes and entry-offset encodings, and in-place file
updates remain unsupported. TTree skims do not recreate aliases, friends or
secondary indexes.
