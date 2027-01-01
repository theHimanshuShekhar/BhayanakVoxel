#!/usr/bin/env bash
# Times all nine levels, and the count tool at the Coast, old and new in turn.
out=~/.cache/bvx-sea-out
old=~/.cache/bvx-before-sea/target/release/examples
new=~/.t3/worktrees/bhayanakvoxel/feat-gpu-sea2-562-fa4921bea14ac4f7/target/release/examples
for run in 1 2; do
  for side in old new; do
    dir=${!side}
    echo "== run $run $side, load $(cut -d' ' -f1-3 /proc/loadavg)"
    "$dir/sea_measure" "$out/logs" time | grep '^time'
  done
done
for side in old new; do
  dir=${!side}
  echo "== count $side, load $(cut -d' ' -f1-3 /proc/loadavg)"
  "$dir/gpu_coarse_count" --place coast
done
