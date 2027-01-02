#!/usr/bin/env bash
# The whole measuring set of #696, into one file: run.sh [out]
# Scenes share the timing lock. Timings (bench) take it alone.
set -u
cd "$(git -C "$(dirname "$0")" rev-parse --show-toplevel)" || exit 1
out=${1:-target/fluids_696.txt}
lock=/tmp/bvx-timing.lock
export CARGO_LOCK_TIMEOUT=14400
flock -s $lock cargo build --release -j 2 -p sim --example fluids_696 || exit 1
bin=target/release/examples/fluids_696

shared() { echo "## $*"; SECONDS=0; timeout 2400 flock -s $lock $bin "$@" 2>&1 || echo "FAILED or timed out ($?)"; echo "(${SECONDS} s)"; }
alone() { echo "## $*"; SECONDS=0; timeout 1200 flock -x $lock $bin "$@" 2>&1 || echo "FAILED or timed out ($?)"; echo "(${SECONDS} s)"; }

{
    date
    uptime
    git rev-parse HEAD

    echo "# What happens"
    for scene in fall upipe dam box; do
        shared $scene
        shared $scene --old
    done
    # Without the stored weight: only the over-full push.
    shared box --no-column
    shared gaps
    shared pond
    shared pond --old
    shared river
    shared river --old

    echo "# Timings (3 runs each, middle value)"
    for threads in 1 4 8; do
        for what in surface falling; do
            alone bench $what --threads $threads
            alone bench $what --threads $threads --old
        done
    done

    echo "# Toward the most active cells inside 4 ms"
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

    echo "# Same hash at every thread count"
    for threads in 1 4 8; do
        shared hash --threads $threads
        shared hash --threads $threads --old
    done
    date
} >"$out"
echo "written to $out"
