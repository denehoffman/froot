#!/usr/bin/env bash
# THROWAWAY: all ROOT files and the executable are private scratch output.
set -euo pipefail
task_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
task_scratch=$(rtk proxy mktemp -d /tmp/froot-pipeline-PROTOTYPE.XXXXXX)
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
rtk proxy root -l -b -q "$task_dir/froot_finish_profile.C(\"$task_scratch\")"
rtk proxy python3 "$task_dir/froot_finish_annotate.py" "$task_scratch"
rtk proxy rustc --edition=2024 "$task_dir/main.rs" -o "$task_scratch/probe"
rtk proxy "$task_scratch/probe" "$task_scratch/froot-finish-profile.root" "$task_scratch/froot-finish-profile.offsets" "$task_scratch" | rtk proxy tee "$task_scratch/report.txt"
task_prefix=$(rtk proxy awk -F= '/^prefix_accepted=/{print $2}' "$task_scratch/report.txt")
[[ $task_prefix =~ ^[0-9]+$ ]] || { printf 'Missing accepted prefix\n' >&2; exit 1; }
# Make the input template unavailable: ordinary readback must use each new file alone.
rtk proxy mv "$task_scratch/froot-finish-profile.root" "$task_scratch/PROTOTYPE-bootstrap-unavailable"
rtk proxy root -l -b -q "$task_dir/froot_finish_readback.C(\"$task_scratch/PROTOTYPE-fits.root\",61)" | rtk proxy tee "$task_scratch/readback-fits.txt"
rtk proxy root -l -b -q "$task_dir/froot_finish_readback.C(\"$task_scratch/PROTOTYPE-prefix.root\",$task_prefix)" | rtk proxy tee "$task_scratch/readback-prefix.txt"
printf 'PROTOTYPE_RUN_OK: Rust output and accepted prefix independently reopened by ROOT %s\n' "$task_version"
