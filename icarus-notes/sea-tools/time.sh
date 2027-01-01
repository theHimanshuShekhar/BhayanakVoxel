#!/usr/bin/env bash
# Times origin/main and the branch in turn, alone on the machine.
out=~/.cache/bvx-sea-out
old=~/.cache/bvx-before-sea/target/release/examples/sea_measure
new=~/.t3/worktrees/bhayanakvoxel/feat-gpu-sea2-562-fa4921bea14ac4f7/target/release/examples/sea_measure
for run in 1 2 3; do
  for side in old new; do
    bin=${!side}
    echo "== run $run $side, load $(cut -d' ' -f1-3 /proc/loadavg)"
    "$bin" "$out/logs" time
  done
done
