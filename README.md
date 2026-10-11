# froot

A Rust library project with CERN ROOT available for development and testing.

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

Build the Rust library with `nix build` and format the flake with `nix fmt`.
