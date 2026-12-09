# RNTuple calibration and TTree reference replay

The [controlled CMU follow-up](controlled/README.md) contains the newer
exclusive-node calibration and same-node reference replay. This report
preserves the original shared-host evidence.

The calibration for [#96](https://github.com/denehoffman/froot/issues/96)
uses the native, streamed, and linked-attribute profiles in the
[RNTuple matrix](README.md). The TTree replay keeps the archived
[#68 proposal](../ttree_calibration/README.md) and its original samples as
the comparison point. That proposal leaves several configurations
inconclusive and has no active release thresholds.

Both campaigns used ROOT 6.40.04, the pinned Python dependencies, and fresh
measurement processes. Each configuration ran seven trials with rotating
engine order and the existing warm-input procedure. Runs used logical
CPUs 4 and 5 on separate physical cores of the Ryzen 7 3700X host. The host
also ran work on those cores and their SMT siblings. The local ext4 volume
was shared. The current run used its `/tmp` bind and the TTree proposal
used its workspace bind. Host load rose from 2.00 to 7.95 during the first
RNTuple pass. These observations inform calibration without establishing
equivalent controlled release conditions.

## RNTuple results

Both runs qualified 336 samples, including 112 independent write readbacks
per run. Of the 18 froot configurations, 11 were stable in the first pass
and 12 in the replay. Nine were stable in both and met the candidate
limits. The initial native startup write, for example, had an 85.03 ms
slowest trial against a 9.83 ms median. During the second pass, the 159.91 ms
slowest native sustained write spent 80.66 ms in finish. Other slow writes
spent most of their time outside finish. These observations leave the
unstable cases inconclusive.

The benchmark settings are the proposed starting point for the controlled
replay. They use a 512-entry batch limit, a 4 MiB decoded target, 128 entries
per output page, 512 entries per output cluster, and a 64 MiB owner budget.
Stable candidate limits use the same margins as the TTree proposal. For
example, the sustained native full read has a 21.431 ms candidate median
ceiling, a 48.40 MB/s logical throughput floor, a 384 KiB accounted source
ceiling, and a 4,608 KiB RSS ceiling.

The regenerated inputs have different raw hashes. A native generator
probe isolated ROOT key timestamp differences between two runs. Across all
six profiles the campaigns match in file size, independent ROOT value
and physical layout checks, and every selected reduction. The diagnostic
records both sets of hashes and requires this evidence for the replay.

## TTree replay

All 1,078 extended and 84 primitive trials qualified for correctness.
The persisted source fingerprints and expected reductions matched the
archived proposal. The extended Rust worker has changed since the reference
to capture more write phases, and the storage mount record differs.

Of 69 froot configurations, 43 fell within the earlier candidate limits.
Twenty-one replay configurations were unstable, including 18 writes. Five
other stable replay configurations lack limits in the original proposal.
These results leave the TTree reference unresolved. No numerical release
limits were activated.

The slowest primitive startup write took 43.59 ms against a 12.62 ms
median. Its setup phase, which includes probing file-sync support, took
38.67 ms. The slowest sustained write spent 90.95 ms in setup out of
209.29 ms elapsed. The replay therefore reproduces the long write tails
observed in the original investigation without establishing an application
regression or a comparable fixed reference.

The archived inputs are the [RNTuple run](evidence/rntuple.json.xz),
[RNTuple replay](evidence/rntuple-retest.json.xz),
[primitive TTree replay](evidence/ttree-primitives.json.xz), and
[extended TTree replay](evidence/ttree-extended.json.xz).
The [diagnostic report](evidence/diagnostic.json.xz) records each candidate
and inconclusive configuration. [Host load samples](evidence/host-load.json)
capture the one-, five-, and fifteen-minute averages at run boundaries.

## Reproduce

Use the [matrix setup](README.md#run) to set `bench_python` to the pinned
Python environment and expose the Nix C++ runtime to those wheels. Set
`bench_storage` to an existing directory on the reference volume and
`bench_output` to an output directory. CPU IDs should match the recorded
core mapping when comparing evidence.

```sh
for run in rntuple rntuple-retest; do
  taskset -c 4,5 "$bench_python" -B benchmarks/rntuple_matrix/matrix.py \
    --trials 7 --storage-dir "$bench_storage" --output "$bench_output/$run.json"
done
taskset -c 4,5 "$bench_python" -B benchmarks/ttree_primitives/run.py \
  --trials 7 --storage-dir "$bench_storage" --output "$bench_output/ttree-primitives.json"
taskset -c 4,5 "$bench_python" -B benchmarks/ttree_matrix/matrix.py \
  --trials 7 --storage-dir "$bench_storage" --output "$bench_output/ttree-extended.json"
python3 -B benchmarks/rntuple_matrix/calibrate.py \
  --rntuple "$bench_output/rntuple.json" --rntuple-retest "$bench_output/rntuple-retest.json" \
  --primitives "$bench_output/ttree-primitives.json" --extended "$bench_output/ttree-extended.json" \
  --output "$bench_output/diagnostic.json"
```

The analyzer verifies the archived TTree reference hashes and records changes
to settings, tools, stored fixtures, and harness sources. The TTree candidate
diagnostics compare stable replays with the previously proposed reference.
Missing candidates and unstable replays remain inconclusive. RNTuple
candidates use the same policy and require comparable, stable results in
both runs within the proposed limits. The analyzer publishes diagnostics
and proposals only.
