#!/usr/bin/env bash
# The load measure (#577) and the inland tile cost, main against the branch, as one timing job.
set -u
bin=$HOME/.cache/bvx-sea-out/bin
out=$HOME/.cache/bvx-sea-out/load
export BHAYANAK_MEMORY_MIB=6144
[ -x "$bin/branch" ] || { echo "no branch binary"; exit 75; }
cd "$out" || exit 1

start() { echo "START load $(cut -d' ' -f1-3 /proc/loadavg), $(awk '/MemAvailable/ {print int($2 / 1048576)}' /proc/meminfo) GiB available, $(date +%T)"; }

one() { # name, client, place, gpu, limit in seconds
    for i in $(seq 12); do
        awk -v l="$(cut -d' ' -f1 /proc/loadavg)" 'BEGIN {exit !(l < 3)}' && break
        sleep 5
    done
    { start; BHAYANAK_CACHE_DIR="$HOME/.cache/bvx-sea-out/map-$2" timeout "$5" "$bin/$2" --gpu-regions "$4" bench --load-near "$3"; } >"$1.out" 2>"$1.err"
    echo "$1: exit $?"
    grep -E '^START|^LOAD [a-z]+: (near ground|bricks arrived|gpu regions:|fill service)' "$1.out"
    grep -E 'complete at' "$1.err"
}

one warm-main main coast on 60
one warm-branch branch coast on 60
for case in "coast off" "coast on" "spawn off"; do
    read -r place gpu <<<"$case"
    for run in 1 2; do
        one "$place-$gpu-main-$run" main "$place" "$gpu" 300
        one "$place-$gpu-branch-$run" branch "$place" "$gpu" 300
    done
done
core=$(taskset -pc $$ | sed 's/.*: //; s/[-,].*//')
for run in 1 2; do
    for b in main branch; do
        echo "== inland tile $b $run"
        start
        taskset -c "$core" "$bin/tile-$b"
    done
done
echo DONE
