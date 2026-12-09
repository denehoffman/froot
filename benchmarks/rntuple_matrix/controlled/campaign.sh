#!/bin/bash
set -euo pipefail
umask 077

stage=$1
work=/scratch/slurm_$SLURM_JOB_ID
results=$stage/campaign-$SLURM_JOB_ID
mkdir -p "$results" "$work"/{inputs,results,bin}
telemetry=
finish() {
    local status=$?
    trap - EXIT
    if [[ -n $telemetry ]]; then
        kill "$telemetry" 2>/dev/null || true
        wait "$telemetry" 2>/dev/null || true
    fi
    cp -a "$work/results/." "$results/"
    printf '%s\n' "$status" > "$results/job.exit"
    exit "$status"
}
trap finish EXIT
test -w "$work"
findmnt -T "$work" -no SOURCE,FSTYPE,TARGET

cp -a "$stage"/{reference,current,rustup,cargo,python,uv-cache} "$work/inputs/"
cp "$stage/bin/uv" "$work/bin/"
root_archive="$stage/root_v6.40.04.Linux-almalinux9.8-x86_64-gcc11.5.tar.gz"
tar -xzf "$root_archive" -C "$work/inputs"
export ROOTSYS="$work/inputs/root"
export LD_LIBRARY_PATH="$ROOTSYS/lib"
test "$("$ROOTSYS/bin/root-config" --version)" = 6.40.04
cat > "$work/bin/root-config" <<'WRAPPER'
#!/bin/bash
if [[ $1 == --cflags ]]; then
    "$ROOTSYS/bin/root-config" --cflags | sed -E 's/-std=c\+\+[0-9]+/-std=c++20/g'
else
    exec "$ROOTSYS/bin/root-config" "$@"
fi
WRAPPER
chmod 700 "$work/bin/root-config"
export CARGO_HOME="$work/inputs/cargo"
export UV_CACHE_DIR="$work/inputs/uv-cache" UV_PYTHON_INSTALL_DIR="$work/inputs/python" UV_OFFLINE=1
export PATH="$work/bin:$ROOTSYS/bin:$work/inputs/rustup/toolchains/1.98.1-x86_64-unknown-linux-gnu/bin:/opt/rh/gcc-toolset-15/root/usr/bin:/usr/bin:/bin"
export CARGO_BUILD_JOBS=4 CARGO_NET_OFFLINE=true
reference="$work/inputs/reference"
current="$work/inputs/current"
capture="$work/results"
export FROOT_CALIBRATION_COMPILER_LOG="$capture/compiler.txt"
cat > "$work/bin/c++" <<'WRAPPER'
#!/bin/bash
set -o pipefail
exec /opt/rh/gcc-toolset-15/root/usr/bin/g++ "$@" 2> >(tee -a "$FROOT_CALIBRATION_COMPILER_LOG" >&2)
WRAPPER
chmod 700 "$work/bin/c++"
uv venv --python 3.13 "$work/venv"
bench_python="$work/venv/bin/python"
uv pip install --python "$bench_python" -r "$current/benchmarks/ttree_primitives/requirements.txt"

read -r cpu_a cpu_b monitor_cpu < <("$bench_python" - <<'PY'
from collections import defaultdict
from pathlib import Path
import os

packages = defaultdict(dict)
for cpu in sorted(os.sched_getaffinity(0)):
    path = Path(f"/sys/devices/system/cpu/cpu{cpu}/topology")
    package = int((path / "physical_package_id").read_text())
    core = int((path / "core_id").read_text())
    packages[package].setdefault(core, cpu)
cores = max(packages.values(), key=len)
if len(cores) < 2:
    raise SystemExit("no two allocated physical cores on one socket")
selected = list(cores.values())[:2]
monitor = next((cpu for group in packages.values() for cpu in group.values() if cpu not in selected), None)
if monitor is None:
    raise SystemExit("no separate physical core for telemetry")
print(*selected, monitor)
PY
)
cpus="$cpu_a,$cpu_b"
{
    date --utc --iso-8601=seconds
    hostname -s
    uname -a
    lscpu -e=CPU,CORE,SOCKET,ONLINE,MINMHZ,MAXMHZ
    scontrol show job -o "$SLURM_JOB_ID"
    findmnt -T "$work" -no SOURCE,FSTYPE,TARGET,OPTIONS
    lsblk -o NAME,ROTA,TYPE,PKNAME,MODEL,FSTYPE,MOUNTPOINTS
    printf 'benchmark affinity %s, telemetry CPU %s\n' "$cpus" "$monitor_cpu"
    for cpu in "$cpu_a" "$cpu_b"; do
        printf 'CPU %s\n' "$cpu"
        for field in topology/thread_siblings_list cpufreq/scaling_governor cpufreq/scaling_driver cpufreq/scaling_min_freq cpufreq/scaling_max_freq; do
            path="/sys/devices/system/cpu/cpu$cpu/$field"
            if [[ -r $path ]]; then printf '%s %s\n' "$field" "$(cat "$path")"; fi
        done
    done
    sha256sum "$root_archive"
    "$ROOTSYS/bin/root-config" --version
    "$ROOTSYS/bin/root-config" --cflags
    root-config --cflags
    c++ --version
    rustc -vV
    "$bench_python" --version
} > "$capture/host.txt" 2>&1
taskset -c "$monitor_cpu" iostat -xdt 15 > "$capture/storage.txt" &
telemetry=$!

benchmark() {
    local phase=$1 repo=$2 script=$3 code=0
    shift 3
    printf '%s %s %s\n' "$(date --utc --iso-8601=seconds)" "$phase" "$(cat /proc/loadavg)"
    (cd "$repo" && taskset -c "$cpus" "$bench_python" -B "$script" "$@" \
        --storage-dir "$work" --output "$capture/$phase.json") || code=$?
    printf '%s\n' "$code" > "$capture/$phase.exit"
    cp "$capture/$phase.exit" "$results/"
    if [[ -f $capture/$phase.json ]]; then cp "$capture/$phase.json" "$results/"; fi
    printf '%s %s exit=%s %s\n' "$(date --utc --iso-8601=seconds)" "$phase" "$code" "$(cat /proc/loadavg)"
    return "$code"
}

benchmark rntuple-smoke "$current" benchmarks/rntuple_matrix/matrix.py --trials 1 --startup 65 --sustained 257 --batch 64
benchmark ttree-smoke "$reference" benchmarks/ttree_matrix/matrix.py --trials 1 --profiles jagged-startup
benchmark extended "$reference" benchmarks/ttree_matrix/matrix.py --trials 7 || true
benchmark primitives "$reference" benchmarks/ttree_primitives/run.py --trials 7 || true
benchmark primitives-retest "$reference" benchmarks/ttree_primitives/run.py --trials 7 || true

cp "$reference/examples/bench_ttree.rs" "$current/examples/bench_ttree.rs"
benchmark extended-current "$current" benchmarks/ttree_matrix/matrix.py --trials 7 || true
benchmark primitives-current "$current" benchmarks/ttree_primitives/run.py --trials 7 || true
(cd "$current" && git show HEAD:examples/bench_ttree.rs > examples/bench_ttree.rs)

cp -a "$current/benchmarks/ttree_calibration" "$reference/benchmarks/"
cp "$current/examples/bench_ttree.rs" "$reference/examples/bench_ttree.rs"
benchmark tuning "$reference" benchmarks/ttree_calibration/sweep.py --trials 7 || true
if [[ -f $capture/extended.json ]] && "$bench_python" - "$reference" "$capture/extended.json" <<'PY'
from pathlib import Path
import sys

sys.path.insert(0, str(Path(sys.argv[1]) / "benchmarks" / "ttree_calibration"))
from propose import load, reference_rows

report = load(Path(sys.argv[2]))
unstable = (r["engine"] == "froot" and r["measurements"]["stability"] == "unstable"
            for r in reference_rows(report, None))
raise SystemExit(0 if any(unstable) else 1)
PY
then
    benchmark extended-retest "$reference" benchmarks/ttree_calibration/investigate.py --initial "$capture/extended.json" || true
fi

benchmark rntuple "$current" benchmarks/rntuple_matrix/matrix.py --trials 7 || true
benchmark rntuple-retest "$current" benchmarks/rntuple_matrix/matrix.py --trials 7 || true
printf 'Campaign ended at %s\n' "$(date --utc --iso-8601=seconds)"
for result in "$capture"/*.exit; do
    test "$(cat "$result")" = 0
done
