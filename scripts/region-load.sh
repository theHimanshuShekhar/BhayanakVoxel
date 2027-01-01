#!/usr/bin/env bash
# The loading of the near ground at Spawn and at a coast (#768), one process a load. Each round
# runs, in turn: main plus the load measure, this branch with `--region-jobs` off, and on, both
# with `--gpu-regions off` (the GPU's ground works by region, #562; name a base whose default is
# the processor). The base is built in a work tree and target folder of its own (target/load-base), so that neither
# build can reuse the other's. Run it on a machine doing nothing else: each run prints the load and
# the other builds and tests it saw. At the end it prints the medians of the times.
# The memory budget sets the starting level of detail, so it sets how much ground is loaded: every
# run is pinned to the same one (6 GiB, or BHAYANAK_MEMORY_MIB). A run on a machine with less free
# prints a higher "starting LOD bias" and is not comparable.
# Usage: scripts/region-load.sh [runs] (3 by default). REGION_LOAD_BASE names another base.
set -euo pipefail
cd "$(dirname "$0")/.."
runs=${1:-3}
base=${REGION_LOAD_BASE:-origin/bench/load-near-main}
tree=$PWD/target/load-base
export BHAYANAK_MEMORY_MIB=${BHAYANAK_MEMORY_MIB:-6144}

git worktree prune
[ -e "$tree/.git" ] || git worktree add --detach "$tree" "$base"
git -C "$tree" checkout -q --detach "$base"
(cd "$tree" && CARGO_TARGET_DIR="$tree/target" cargo build --release -p client)
cargo build --release -p client
main=$tree/target/release/client
branch=${CARGO_TARGET_DIR:-target}/release/client

log=$(mktemp)
trap 'rm -f "$log"' EXIT
echo "base $(git -C "$tree" log -1 --format='%h %s'), branch $(git log -1 --format='%h %s')"
others() {
    local found
    found=$(ps -eo comm= | grep -cxE 'cargo|rustc|cargo-nextest|clippy-driver' || true)
    echo "$(uptime | sed 's/.*load average/load average/'); $(nproc) threads for this shell; $found other build or test processes"
}
for place in spawn coast; do
    for run in $(seq "$runs"); do
        for build in main off on; do
            case $build in
                main) client=$main switch= ;;
                off) client=$branch switch='--gpu-regions off' ;;
                on) client=$branch switch='--gpu-regions off --region-jobs' ;;
            esac
            echo "== $place, run $run, $build"
            others
            # shellcheck disable=SC2086 # $switch is none, one or more words.
            out=$("$client" bench --load-near "$place" $switch | grep -E '^LOAD|starting LOD bias')
            echo "$out"
            sed -n "s/^LOAD/$build LOAD/p" <<<"$out" >>"$log"
        done
    done
done

# The median of the numbers in the file of one a line on standard input.
median() { sort -g | awk '{a[NR] = $1} END {if (NR) print (a[int((NR + 1) / 2)] + a[int(NR / 2) + 1]) / 2; else print "-"}'; }
# The number after `$3` in the lines of place `$1` and build `$2` that match `$4`.
pick() { grep "^$2 LOAD $1: $4" "$log" | grep -oE "(^|[ (,])$3 [0-9.]+" | awk '{print $NF}' | median; }
echo
echo "medians of $runs runs: main, off, on"
for place in spawn coast; do
    for m in 25 50 100; do
        echo "$place, ground to $m m, s:" $(for b in main off on; do pick "$place" "$b" "$m m" 'near ground'; done)
    done
    for part in pack_ms receive hold take 'of which tree' upload; do
        echo "$place, scene thread $part, ms:" $(for b in main off on; do pick "$place" "$b" "$part" 'scene thread pack_ms'; done)
    done
    echo "$place, bricks arrived:" $(for b in main off on; do pick "$place" "$b" 'bricks arrived' 'bricks arrived'; done)
    echo "$place, workers held back, s:" $(for b in main off on; do pick "$place" "$b" 'held back' 'bricks arrived'; done)
done
