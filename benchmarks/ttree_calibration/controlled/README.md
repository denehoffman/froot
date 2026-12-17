# Controlled TTree calibration

Slurm job 1932363 reserved one CMU QCD compute node. It ran the reference
and replay on the same Xeon E5-2670 v3 host, with benchmark workers pinned
to logical CPUs 0 and 1 on separate physical cores and files written to
node-local XFS scratch. The governor was `performance`. The job used the
CERN ROOT 6.40.04 AlmaLinux binary, GCC 15.2.1, Rust 1.98.1, and Python
3.13.15 with the existing package pins. [CMU node-local scratch documentation](https://qcd.phys.cmu.edu/)
[CERN ROOT binaries](https://root.cern/releases/release-64004/)

The reference runtime is `a1cc49d40df0f837d3a13b1fba3393cb6277f98f`. The
current replay uses runtime revision `8e729b96c883bdda4093fad0d0db15b25fbff807`
with the reference TTree benchmark worker restored in the scratch checkout.
This keeps the timed workload, fixture, and worker identical. The
phase-instrumented worker is used only by the tuning and outlier runs.
The local mount, warm-source procedure, file-sync endpoint, and fresh
process requirement are recorded in each archive.

| Evidence | Qualified samples |
| --- | ---: |
| [Extended reference](evidence/extended.json.xz) | 1,078 |
| [Primitive reference](evidence/primitives.json.xz) | 84 |
| [Primitive reference replay](evidence/primitives-retest.json.xz) | 84 |
| [Extended outlier investigation](evidence/extended-retest.json.xz) | 63 |
| [Tuning sweep](evidence/tuning.json.xz) | 336 |
| [Extended current replay](evidence/extended-current.json.xz) | 1,078 |
| [Primitive current replay](evidence/primitives-current.json.xz) | 84 |

The sustained jagged sweep again selected a 512-entry, 64 KiB decoded read
target and a 2,048-entry write basket. The selected read targets were within
4.9% of the fastest stable median in both modes. The write target had the
fastest stable median for both codecs. [Candidate limits and tuning profiles](proposal.json)

The reference supports candidate limits for 59 of 69 froot configurations.
Nine extended reference configurations were unstable. The targeted replay
resolved six of those observations, while sparse-clones zlib and custom
version 2 raw and zlib write timings were still unstable. Sync and close
took 37.38 ms of the slowest 38.67 ms sparse-clones write. They took 42.91 ms
of the slowest 48.54 ms custom raw write and 32.85 ms of the slowest 34.12 ms
custom zlib write. The primitive startup write also became unstable in its
replay. The report retains all these observations and withholds affected limits.

To regenerate the proposal using the recorded reports, run the following
from the checkout root. The controlled archives keep the existing
[calibration method](../README.md#proposed-limits).

```sh
bench_evidence=benchmarks/ttree_calibration/controlled/evidence
python3 -B benchmarks/ttree_calibration/propose.py \
  --extended "$bench_evidence/extended.json.xz" \
  --primitives "$bench_evidence/primitives.json.xz" \
  --tuning "$bench_evidence/tuning.json.xz" \
  --extended-retest "$bench_evidence/extended-retest.json.xz" \
  --primitives-retest "$bench_evidence/primitives-retest.json.xz" \
  --output /tmp/froot-controlled-ttree-proposal.json
```
