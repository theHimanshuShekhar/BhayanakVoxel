#!/usr/bin/env bash
# Times today's main and the merged branch in turn, then the count tool at the Coast.
out=~/.cache/bvx-sea-out
old=~/.cache/bvx-before-sea/target/release/examples/sea_measure
new=~/.t3/worktrees/bhayanakvoxel/feat-gpu-sea2-562-fa4921bea14ac4f7/target/release/examples/sea_measure
for run in 1 2 3 4 5 6 7 8; do
  for side in old new; do
    bin=${!side}
    echo "== run $run $side, load $(cut -d' ' -f1-3 /proc/loadavg)"
    "$bin" "$out/logs" time | grep '^time'
  done
done
