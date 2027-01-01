#!/usr/bin/env bash
# The load measure (#577), main against the branch. One process a load, each alone on the machine.
# Usage: load.sh <main client> <branch client>
set -u
main=$1
branch=$2
out=$HOME/.cache/bvx-sea-out/load
mkdir -p "$out"
export BHAYANAK_MEMORY_MIB=6144

# Runs under the timing lock: waits (up to 3 minutes) for the load to settle and for 8 GB free,
# notes both, then runs the client with a limit of 6 minutes.
inner='
for i in $(seq 36); do
    load=$(cut -d" " -f1 /proc/loadavg)
    free=$(awk "/MemAvailable/ {print int(\$2 / 1048576)}" /proc/meminfo)
    if awk "BEGIN {exit !($load < 2.0 && $free >= 8)}"; then break; fi
    sleep 5
done
echo "START load $(cat /proc/loadavg), $free GiB available, $(date +%T)"
exec timeout 360 "$@"
'

one() { # name, client, place, gpu
    ~/.local/bin/bvx-run --timing bash -c "$inner" _ "$2" --gpu-regions "$4" bench --load-near "$3" \
        >"$out/$1.out" 2>"$out/$1.err"
    echo "$1: exit $?"
    grep -E '^START|^LOAD [a-z]+: (near ground|bricks arrived|gpu regions:|fill service|CPU workers)' "$out/$1.out"
}

one warm-main "$main" coast on
one warm-branch "$branch" coast on
for case in "coast off" "coast on" "spawn off"; do
    read -r place gpu <<<"$case"
    for run in 1 2; do
        one "$place-$gpu-main-$run" "$main" "$place" "$gpu"
        one "$place-$gpu-branch-$run" "$branch" "$place" "$gpu"
    done
done
echo DONE
