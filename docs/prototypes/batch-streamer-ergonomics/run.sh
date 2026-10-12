#!/usr/bin/env bash
# THROWAWAY. Invoke from the repository's existing direnv development shell.
set -eu
prototype_dir="$(cd -- "$(dirname -- "$0")" && pwd)"
prototype_build="$(mktemp -d /tmp/froot-ergonomics-build.XXXXXX)"
trap 'rm -rf -- "$prototype_build"' EXIT
rtk proxy rustc --edition=2024 --crate-name ergonomic_model --crate-type=lib "$prototype_dir/model.rs" -o "$prototype_build/libergonomic_model.rlib"
rtk proxy rustc --edition=2024 "$prototype_dir/walkthrough.rs" --extern "ergonomic_model=$prototype_build/libergonomic_model.rlib" -o "$prototype_build/walkthrough"
rtk proxy "$prototype_build/walkthrough"
