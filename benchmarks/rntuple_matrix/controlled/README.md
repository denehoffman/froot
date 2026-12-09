# Controlled RNTuple calibration

CMU Slurm job 1932363 reserved all 40 logical CPUs on one node. Benchmark
workers used two physical cores with the performance governor. Each
configuration ran seven fresh-process trials in rotating order on local XFS.
The job used the CERN ROOT 6.40.04 AlmaLinux binary and the same tools and
storage for both formats. [Host and toolchain record](evidence/host.txt)
[Storage telemetry](evidence/storage.txt.xz)
[TTree reference and tuning](../../ttree_calibration/controlled/README.md)

The two RNTuple runs qualified all 672 samples, including 224 independent
write readbacks. The source sizes, ROOT layout and value checks, and selected
reductions matched. ROOT key timestamps changed the raw fixture hashes,
which the diagnostic records for both runs. Of 18 froot configurations, 16
were stable in both runs and within their candidate limits. Native and
streamed startup copies remain inconclusive. [First run](evidence/rntuple.json.xz)
[Replay](evidence/rntuple-retest.json.xz)

The first streamed startup write peaked at 87.97 ms with 65.44 ms in finish.
In the second run, the slowest native startup write took 91.83 ms with
40.77 ms in finish. The slowest streamed startup write took 97.71 ms with
15.62 ms in finish, with the remainder in setup and copy. Both runs covered
the declared file-sync boundary and reopened each output with ROOT.

The same-node TTree comparison matched the fixed workload, tools, and
benchmark worker. Of 69 froot configurations, 55 met the proposed limits.
Eleven had unstable current timings and three more lacked a stable reference
candidate. The combined diagnostic retains the candidate bounds and the
individual unresolved configurations. [Combined diagnostic](evidence/diagnostic.json.xz)

The compute node used a rotating disk for XFS scratch, the operating system,
and its logs. The alternate idle node also put scratch and system volumes
on one rotating disk. The exclusive CPU allocation improved the number
of stable profiles, but the observed write variation leaves the full
reference incomplete. The candidate values remain proposals.

## Reproduce

The [Slurm payload](campaign.sh) records the execution order, CPU selection,
and scratch setup. Its staging argument points to shallow reference and
current checkouts, a cached uv 0.12.17 environment with Python 3.13 and
the pinned wheels, the locked Rust 1.98.1 toolchain and Cargo caches, and
the official `root_v6.40.04.Linux-almalinux9.8-x86_64-gcc11.5.tar.gz`
archive. Run it on an exclusive node with node-local storage. The archived
run used the green partition, four task CPUs, and one exclusive node.
[CERN ROOT 6.40.04 binaries](https://root.cern/releases/release-64004/)

To recompute the comparison and candidate limits from the archives, run
the following from the checkout root.

```sh
ttree=benchmarks/ttree_calibration/controlled
rntuple=benchmarks/rntuple_matrix/controlled
python3 -B benchmarks/rntuple_matrix/calibrate.py \
  --ttree-proposal "$ttree/proposal.json" \
  --rntuple "$rntuple/evidence/rntuple.json.xz" \
  --rntuple-retest "$rntuple/evidence/rntuple-retest.json.xz" \
  --primitives "$ttree/evidence/primitives-current.json.xz" \
  --extended "$ttree/evidence/extended-current.json.xz" \
  --output /tmp/froot-controlled-diagnostic.json
```
