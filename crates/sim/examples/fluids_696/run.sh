#!/usr/bin/env bash
# The whole measuring set of #696, into one file: run.sh [out]
# The most important answers come first. Each result is written as soon as it is known, so a run that
# is cut short still leaves what it measured. Scenes share the timing lock; timings take it alone.
set -u
cd "$(git -C "$(dirname "$0")" rev-parse --show-toplevel)" || exit 1
out=${1:-target/fluids_696.txt}
lock=/tmp/bvx-timing.lock
export CARGO_LOCK_TIMEOUT=14400
flock -s $lock cargo build --release -j 2 -p sim --example fluids_696 || exit 1
bin=target/release/examples/fluids_696

shared() { echo "## $*"; SECONDS=0; timeout 3600 flock -s $lock $bin "$@" 2>&1 || echo "FAILED or timed out ($?)"; echo "(${SECONDS} s)"; }
alone() { echo "## $*"; SECONDS=0; timeout 1200 flock -x $lock $bin "$@" 2>&1 || echo "FAILED or timed out ($?)"; echo "(${SECONDS} s)"; }

{
    date
    uptime
    git rev-parse HEAD
    git status --short

    echo "# 1. Cost at 50,000 active cells (3 runs each, middle value)"
    for threads in 8 4 1; do
        for what in surface falling; do
            alone bench $what --threads $threads
            alone bench $what --threads $threads --old
        done
    done
    echo "# What each saving is worth (same result with and without)"
    for switch in --no-skip --no-cache; do
        for what in surface falling; do
            alone bench $what --threads 8 $switch
        done
    done

    echo "# 2. Dam break and fall"
    for scene in dam fall; do
        shared $scene
        shared $scene --old
    done

    echo "# 3. The 240 m3 pond"
    shared pond
    shared pond --old

    echo "# 4. Rivers: still water first (it ends when at rest), then the set flow, one case at a time"
    shared river still
    shared river --old
    for case in alone dammed breached; do
        shared river set $case
    done

    echo "# 5. Rest, walls and U-pipe"
    for scene in upipe box; do
        shared $scene
        shared $scene --old
    done
    # Without the stored weight: only the over-full push.
    shared box --no-column
    shared gaps
    # The two switches that let more water sleep (they change the result).
    for switch in "--rest 25" "--film 500"; do
        for scene in dam upipe box; do
            shared $scene $switch
        done
    done
    shared pond --rest 25

    echo "# 6. Toward the most active cells inside 4 ms"
    for cells in 2000 6000 12500 25000 100000 200000; do
        for what in surface falling; do
            case $cells in
            2000 | 6000) alone bench $what --cells $cells --threads 8 ;;
            100000 | 200000) alone bench $what --cells $cells --threads 8 --old ;;
            *)
                alone bench $what --cells $cells --threads 8
                alone bench $what --cells $cells --threads 8 --old
                ;;
            esac
        done
    done

    echo "# 7. Same hash at every thread count"
    for threads in 1 4 8; do
        shared hash --threads $threads
        shared hash --threads $threads --old
    done
    date
} >"$out"
echo "written to $out"
