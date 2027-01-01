#!/usr/bin/env bash
# Interleaved inland tile timing, main and branch, on one core.
for i in $(seq 1 60); do l=$(cut -d" " -f1 /proc/loadavg); awk -v l=$l "BEGIN{exit !(l<4)}" && break; sleep 5; done
for r in 1 2 3; do
  for b in main:~/.cache/bvx-before-sea/target/release/examples/tile_time branch:~/.t3/worktrees/bhayanakvoxel/feat-gpu-sea2-562-fa4921bea14ac4f7/target/release/examples/tile_time; do
    echo "== ${b%%:*} run $r, load $(cut -d" " -f1 /proc/loadavg)"
    taskset -c 4 ${b#*:}
  done
done
