# TTree tuning and release threshold proposal

This is the review artifact for [froot #68](https://github.com/denehoffman/froot/issues/68).
The settings and limits are candidates for the recorded reference conditions.
Release defaults and thresholds require explicit approval before activation.
The [controlled CMU replay](controlled/README.md) records the follow-up
reference, tuning sweep, and file-sync stability findings.

## Recorded conditions

The reference measures froot revision `a1cc49d40df0f837d3a13b1fba3393cb6277f98f`
on December 8, 2026. The host uses a Ryzen 7 3700X, Linux 6.18.66 on x86-64,
and ext4 on local NVMe. Workers were pinned to logical CPUs 4 and 5 on two
physical cores, with the `schedutil` governor and no CPU quota. Host load
averages during the session were roughly 1.0–3.5. The cores, their SMT
siblings, clock frequencies, and device queues were shared with the host.
The archives record ROOT 6.40.04, uproot 5.7.7, Rust 1.98.1, GCC 16.2.0,
Python 3.13.18, the build flags, dependencies, and benchmark source hashes.

Each trial starts a fresh worker. Trials reading a file attempt to warm the
whole input before measurement. Direct ROOT and uproot caches follow the settings in the
[primitive](../ttree_primitives/README.md) and [extended matrix](../ttree_matrix/README.md)
protocols. Comparison order rotates. The tuning grid also alternates sweep
direction. Read time spans file open through consumption. Extended writes
and tuning writes include source decode and destination finalization, file
sync, and close. The primitive write starts with prepared native input.
Every output was independently reopened with ROOT after timing. The archives
retain every read reduction, output validation, sample, and qualification
status. The extended report also lists comparator combinations for which no
equivalent adapter is available.

Logical MB/s uses 1,000,000 bytes per MB and counts requested or written
value widths, including variable payload values and excluding synthetic
shape markers. Source I/O and ROOT basket bytes have separate counters when
available. Linux `VmHWM` is fresh-process peak RSS in KiB and includes runtime
setup. The froot accounted peaks cover storage charged to each file owner.
Source and destination peaks are measured separately. Caller-owned data,
thread stacks, OS caches, and output storage are outside those owner peaks.
The measured configurations retain the 64 MiB owner admission budget.

| Evidence | Qualified trials | Coverage |
| --- | ---: | --- |
| [Extended reference](evidence/extended.json.xz) | 1,078 / 1,078 | 16 profiles, including 336 independently validated writes |
| [Primitive reference](evidence/primitives.json.xz) | 84 / 84 | 4,096 and 1,048,593 entries, three engines |
| [Tuning sweep](evidence/tuning.json.xz) | 336 / 336 | 97 and 98,317 jagged rows, 84 independently validated writes |
| [Extended investigation](evidence/extended-retest.json.xz) | 133 / 133 | All 19 unstable froot reference configurations |
| [Primitive investigation](evidence/primitives-retest.json.xz) | 84 / 84 | Complete replay, including the unstable froot startup write |

## Proposed tuning

The read sweep independently varies event caps (128, 512, 2,048) and desired
decoded bytes (4 KiB, 64 KiB, 4 MiB), with the same 512-entry source basket
target for the full read and projection. The writer sweep uses raw and zlib
at the three basket targets while holding source reads at 512 events and
64 KiB. KiB and MiB use powers of 1,024. For each operation, the selector
requires a stable sustained result within 10% of the fastest stable median
for every applicable projection or codec. It then favors the lowest
worst-case observed owner peak.

| Candidate | Sustained median | Worst observed owner peak across the pair |
| --- | --- | ---: |
| Read target, 512 events and 64 KiB decoded | 24.57 ms full, 15.58 ms projected | 325,897 B |
| Writer basket target, 2,048 entries | 212.78 ms raw, 101.26 ms zlib | 1,329,271 B destination |

The selected read target was within 1.9% of the fastest sustained median
for either read mode. The 2,048-entry writer had the fastest stable median
for both sustained codecs. These are sustained jagged workload settings.
Review the effect on the complete matrix before adopting them for other
profiles or replacing the reference configuration.

## Proposed limits

[proposal.json](proposal.json) records the median, minimum, maximum, and
median absolute deviation (MAD) for each configuration, including comparator
results. It proposes limits for 48 stable froot reference configurations.
The elapsed median ceiling is 1.25 times the reference median, rounded up to
the next microsecond. The exact 1.25× relative ceiling also applies on a
comparable rerun. The operations/s and logical MB/s floors correspond to the
rounded elapsed ceiling. Each accounted owner peak ceiling is 1.15 times
the largest observed peak, rounded up to 64 KiB. The RSS ceiling is 1.20
times the largest observed `VmHWM`, rounded up to 256 KiB. These margins are
proposed policy choices. The owner peak ceilings are benchmark regression
limits within the existing admission contract.

| Reference configuration | Elapsed median ceiling | Operations/s floor | Logical MB/s floor | Accounted owner ceiling | RSS ceiling |
| --- | ---: | ---: | ---: | --- | ---: |
| Extended sustained jagged full read | 7.589 ms | 3.242 million rows | 100.19 | 384 KiB source | 4,864 KiB |
| Extended sustained jagged zlib write | 41.983 ms | 585,975 rows | 18.11 | 384 KiB source, 1,344 KiB destination | 5,120 KiB |

A configuration is unstable if MAD divided by the median exceeds 10% or if
the slowest sample exceeds 1.5 times the median. At least seven qualified
trials are required and any invalid trial leaves the configuration incomplete.
Limits are withheld for the 20 unstable froot reference configurations and
for the primitive sustained write flagged in the replay. The replay samples
remain separate from the original measurements.

## Instability investigation

Five of six startup tuning writes were unstable. For example, the slowest
raw 2,048-entry write spent 47.43 ms of 51.42 ms syncing and closing its
destination. The slowest zlib 128-entry write spent 35.56 ms of 36.49 ms
in that phase. The raw finalization and zlib compression work is included
in elapsed time, with finalization recorded separately. The warm input
procedure does not control destination synchronization latency.

All five flagged reads were stable in the extended replay. All 14 flagged
writes remained unstable. Sync and close took 82–98% of elapsed time in
the slowest trial of each write configuration. The primitive startup write
also remained unstable. Its slowest trial took 42.47 ms, with 35.31 ms in
setup, which includes the opening file-sync capability probe. The primitive
sustained write, stable in the initial reference, had 14.6% relative MAD in
the replay. The extended replay archive records the original fixture paths
and generation timings. The regenerated fixtures matched the original
hashes and pass counts before measurement.

One full startup tuning read and seven extended ROOT or uproot comparator
configurations were also unstable and await controlled retesting. The full
primitive replay covers the unstable primitive uproot startup write, which
remained unstable. Comparator timings are descriptive.

## Reproduce and review

Use the pinned Nix shell and the Python environment from the
[primitive setup](../ttree_primitives/README.md#run). In the commands below,
set `bench_python` to its Python executable and `bench_storage` to an
existing directory on the reference volume. Use CPU IDs with the same core
and SMT mapping on the reference host.

First run the reference at the recorded froot revision with its original
benchmark worker. Then copy this calibration directory into that checkout
and apply the calibration revision’s `examples/bench_ttree.rs` diff against
the recorded revision, keeping the runtime source and checkout revision fixed.
The Rust changes add worker controls and phase measurements for tuning and
investigation. The archives identify both worker versions by source hash.

```sh
bench_cxx_library=$(c++ -print-file-name=libstdc++.so.6)
export LD_LIBRARY_PATH="${bench_cxx_library%/*}${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
bench_output=$(mktemp -d)

# Original worker
taskset -c 4,5 "$bench_python" -B benchmarks/ttree_matrix/matrix.py \
  --trials 7 --storage-dir "$bench_storage" --output "$bench_output/extended.json"
taskset -c 4,5 "$bench_python" -B benchmarks/ttree_primitives/run.py \
  --trials 7 --storage-dir "$bench_storage" --output "$bench_output/primitives.json"

# Calibration worker applied
taskset -c 4,5 "$bench_python" -B benchmarks/ttree_calibration/sweep.py \
  --storage-dir "$bench_storage" --output "$bench_output/tuning.json"
taskset -c 4,5 "$bench_python" -B benchmarks/ttree_calibration/investigate.py \
  --initial "$bench_output/extended.json" --storage-dir "$bench_storage" \
  --output "$bench_output/extended-retest.json"
taskset -c 4,5 "$bench_python" -B benchmarks/ttree_primitives/run.py \
  --trials 7 --storage-dir "$bench_storage" --output "$bench_output/primitives-retest.json"
```

Regenerate the proposal from the archived inputs with Python 3.11 or newer.
The same tool also accepts uncompressed reports from a replay.

```sh
bench_evidence=benchmarks/ttree_calibration/evidence
python3 -B benchmarks/ttree_calibration/propose.py \
  --extended "$bench_evidence/extended.json.xz" \
  --primitives "$bench_evidence/primitives.json.xz" \
  --tuning "$bench_evidence/tuning.json.xz" \
  --extended-retest "$bench_evidence/extended-retest.json.xz" \
  --primitives-retest "$bench_evidence/primitives-retest.json.xz" \
  --output /tmp/froot-ttree-proposal.json
```

Before approving a fixed reference, repeat inconclusive cases with exclusive
physical cores and their SMT siblings, a recorded clock policy, and a quiet
dedicated filesystem. Capture host load and storage activity, keep the same
warm procedure, check source and output verification, and alternate order.
Keep all samples and any invalid-run reasons. Compare only equivalent work
under comparable conditions, and rerun the approved source revision when
host, toolchain, fixture, or settings differ. Archive superseded evidence
and obtain explicit approval for any recalibration. Apply the existing
[correctness and resource gates](../../docs/design/acceptance-gates.md) to
every profile and every update.
