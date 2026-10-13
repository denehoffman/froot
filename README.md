# froot

A Rust library project with CERN ROOT available for development and testing.

The implemented slices open finalized small ROOT 6.40.04 files and inspect
directory key descriptors from local, memory, or caller-provided storage.
Names, titles, classes, cycles, and physical record sizes remain separate.
Key inspection does not load object payloads; unknown classes are discoverable.
Directory views support explicit nested navigation and literal-name lookup with
latest or exact cycles. Missing keys return `None`; exact lookup never falls
back to a lower cycle. `/` and `;` in names do not infer paths or cycles.

```rust
use froot::{ReadOptions, RootFile};
use froot::io::MemorySource;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let bytes = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/root_keys/keys.root"));
let file = RootFile::from_source(
    MemorySource::new(bytes.as_slice()),
    ReadOptions::with_budget(16_384)?,
)?;
for key in file.keys() {
    let key = key?;
    println!("{};{} ({})", String::from_utf8_lossy(key.name()),
        key.cycle(), String::from_utf8_lossy(key.class_name()));
}
# Ok(())
# }
```

```rust
use froot::{ReadOptions, RootFile};
use froot::io::MemorySource;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let bytes = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/root_keys/directories.root"));
let file = RootFile::from_source(MemorySource::new(bytes.as_slice()), ReadOptions::with_budget(32_768)?)?;
let root = file.root_directory();
let literal = root.key_latest(b"literal/slash;7")?.unwrap();
assert_eq!(literal.cycle(), 1);
let key = root.key_exact(b"nested", 1)?.unwrap();
let nested = root.open_directory(&key)?;
assert_eq!(nested.key_latest(b"same")?.unwrap().title(), b"nested value");
# Ok(())
# }
```

For a local file, use `RootFile::open(path, options)`. External implementations
use the public `ByteSource` trait without mandatory `Send`/`Sync` bounds;
`FileSource`, `MemorySource`, and `CursorSource` supply standard adapters.
The source must have a captured length and stable contents. Failed reads have
unspecified buffer contents and never produce a partial file inventory.

These slices require an explicit nonzero owner budget. `accounting()` reports
retained framework metadata and opening workspace against that limit. Caller
source storage, allocator overhead, bounded diagnostics and process/runtime
stacks are excluded; this is not an RSS limit. Automatic capacity detection and
shared retained-batch accounting follow in #23. Open directory indexes share
the file's existing limit. Their views borrow the file and release index charges
on drop; a child view remains usable after its parent view is dropped. Lookup
and raw key getters use already loaded metadata and perform no hidden I/O.
Foreign-file and wrong-directory key descriptors are rejected before I/O.

Delivered format scope is 32-bit file positions, ROOT file version 64004,
directory header version 5 and key version 4, with uncompressed key lists and
directory headers. The admitted stored directory class label is `TDirectory`;
it is preserved even though ROOT presents that class as `TDirectoryFile`.
Unsupported structure produces an explicit error. Payload codecs, object and
dataset reads/writes and large-position profiles
remain subsequent tickets; this is not the complete TTree release milestone.

## Development

The Nix flake provides Cargo, rustc, Clippy, rustfmt, rust-analyzer, ROOT,
CMake, pkg-config, and a C++ compiler. `flake.lock` pins the environment.

Enter the shell explicitly with:

```sh
nix develop
```

For automatic activation, use direnv with its shell hook enabled:

```sh
printf 'use flake .\n' > .envrc
direnv allow
```

The local `.envrc` is excluded by the author's global Git ignore.
nix-direnv caches the environment when installed. Its cache lives in `.direnv/`.

Inside the environment:

```sh
cargo check
cargo test
root-config --version
root -l -b -q
```

ROOT's interpreter can run C++ macros to generate and inspect test fixtures.
`ROOTSYS` points to the ROOT installation. The Rust library itself has no ROOT
dependency.

Routine checks require no ROOT installation:

```sh
cargo check --locked
cargo test --locked
python3 tests/fixtures/root_keys/generate.py --check
```

Pinned producer/readback checks run separately:

```sh
direnv exec . python3 tests/fixtures/root_keys/generate.py --verify
```

See [the fixture corpus](tests/fixtures/root_keys/README.md) for regeneration,
provenance and traceable malformed variants. Container framing follows ROOT's
[TFile layout](https://root.cern.ch/doc/v640/TFile_8cxx_source.html) and
[directory key-list reader](https://root.cern.ch/doc/v640/TDirectoryFile_8cxx_source.html),
with the admitted layout checked against the pinned producer bytes.

Build the Rust library with `nix build` and format the flake with `nix fmt`.
