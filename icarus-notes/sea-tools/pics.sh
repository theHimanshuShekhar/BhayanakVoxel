#!/usr/bin/env bash
# Before and after pictures of the sea (#562): find the places, draw them with both clients.
set -u
work=~/.t3/worktrees/bhayanakvoxel/feat-gpu-sea2-562-fa4921bea14ac4f7
main=$HOME/.cache/bvx-before-sea
out=$HOME/.cache/bvx-sea-out/pics
bin=$HOME/.cache/bvx-sea-out/bin
mkdir -p "$out"
free=$(awk '/MemAvailable/ {print int($2 / 1048576)}' /proc/meminfo)
[ "$free" -ge 8 ] || { echo "only $free GiB free"; exit 75; }
if [ ! -s "$out/shots.toml" ]; then
    cp "$HOME/.cache/bvx-sea-tools/sea_places.rs" "$work/crates/planet-gen/examples/sea_places.rs"
    (cd "$work" && cargo run --release -p planet-gen --example sea_places -- "$out/shots.toml")
    status=$?
    rm "$work/crates/planet-gen/examples/sea_places.rs"
    [ $status = 0 ] || exit $status
fi
for side in main:"$main" branch:"$work"; do
    name=${side%%:*}
    (cd "${side#*:}" && "$bin/$name" --gpu-regions off lookdev --out "$out/$name" --shots "$out/shots.toml" --size 1600x900 --spp 2)
    echo "$name exit $?"
done
echo DONE
