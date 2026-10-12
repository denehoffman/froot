#!/usr/bin/env bash
# THROWAWAY producer/oracles and adapters; private scratch, no metadata spilling.
set -euo pipefail
task_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
task_scratch=$(rtk proxy mktemp -d /tmp/froot-rntuple-boundary-PROTOTYPE.XXXXXX)
cleanup() {
  if [[ ${FROOT_PROTOTYPE_KEEP:-0} == 1 ]]; then
    printf 'PROTOTYPE scratch retained: %s\n' "$task_scratch"
  else
    rtk proxy rm -r -- "$task_scratch"
  fi
}
trap cleanup EXIT
task_version=$(rtk proxy root-config --version)
[[ $task_version == 6.40.04 ]] || { printf 'Expected project ROOT 6.40.04, got %s\n' "$task_version" >&2; exit 1; }
for task_probe in native stream attribute; do
  rtk proxy root -l -b -q "$task_dir/${task_probe}_probe.C(\"$task_scratch\")" | rtk proxy tee "$task_scratch/${task_probe}-oracle.txt"
done
rtk proxy rustc --edition=2024 "$task_dir/main.rs" -o "$task_scratch/probe"
rtk proxy "$task_scratch/probe" "$task_scratch" | rtk proxy tee "$task_scratch/adapter-report.txt"
printf 'RNTUPLE_BOUNDARY_RUN_OK: pinned producer/oracles and Rust adapters; no full Rust RNTuple engine claim\n'
