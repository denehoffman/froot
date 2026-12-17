# froot documentation

- [User guide](book/guide/README.md) covers installation, dataset iteration
  and skimming, directory navigation, and named object I/O.
- [Specialist reference](book/reference/README.md) covers typed mappings, class
  codecs, storage layouts, linked attributes, and resource guarantees.
- [Developer notes](development.md) cover fixtures, independent ROOT
  readback, feature profiles, and benchmarks.
- [Releasing froot](releasing.md) covers CI, versioning and crates.io credentials.
- [Publishing options](publishing.md) record the documentation formats and
  possible hosting choices.

## Build locally

From the repository root, build the mdBook with the pinned shell.

```sh
nix develop -c mdbook build
```

Open `target/book/index.html` or run `nix develop -c mdbook serve --open`
for a local preview that reloads as you edit. With mdBook 0.5, Python 3,
and Git installed, the same `mdbook` commands work directly.

Run `cargo doc --no-deps --open` from the checkout for the API reference
generated from the public Rust types and methods.
