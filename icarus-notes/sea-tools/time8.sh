#!/usr/bin/env bash
# Coast levels 7 and 8 only, on one core, main and the branch in turn.
out=~/.cache/bvx-sea-out
old=~/.cache/bvx-before-sea/target/release/examples/sea_measure
new=~/.t3/worktrees/bhayanakvoxel/feat-gpu-sea2-562-fa4921bea14ac4f7/target/release/examples/sea_measure
core=$(taskset -pc $$ | sed 's/.*: //; s/[-,].*//')
for run in 1 2 3 4 5 6; do
  for side in old new; do
    bin=${!side}
    taskset -c "$core" "$bin" "$out/logs" time8 | sed -n "s/^one/$side/p"
  done
done
