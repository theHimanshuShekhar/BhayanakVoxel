#!/usr/bin/env bash
# Before and after pictures of the sea (#562), with a 10 m ring for both clients.
# The wide views come first, for both sides; the low views after.
set -u
work=~/.t3/worktrees/bhayanakvoxel/feat-gpu-sea2-562-fa4921bea14ac4f7
main=$HOME/.cache/bvx-before-sea
out=$HOME/.cache/bvx-sea-out/pics
bin=$HOME/.cache/bvx-sea-out/bin
export BHAYANAK_LOOKDEV_RING_M=10
free=$(awk '/MemAvailable/ {print int($2 / 1048576)}' /proc/meminfo)
[ "$free" -ge 8 ] || { echo "only $free GiB free"; exit 75; }
python3 -I - "$out" <<'PY'
import re, sys
out = sys.argv[1]
shots = ["[[shot]]" + s for s in open(out + "/shots.toml").read().split("[[shot]]")[1:]]
by_name = {re.search(r'name = "(.*)"', s).group(1): s for s in shots}
for file, names in (("wide", ("reef coast wide", "frozen edge high")), ("low", ("reef coast low", "frozen edge low"))):
    open(f"{out}/{file}.toml", "w").write("".join(by_name[n] for n in names))
PY
for file in wide low; do
    for side in main:"$main" branch:"$work"; do
        name=${side%%:*}
        echo "== $name $file $(date +%T) load $(cut -d' ' -f1-3 /proc/loadavg)"
        (cd "${side#*:}" && BHAYANAK_CACHE_DIR="$HOME/.cache/bvx-sea-out/map-$name" "$bin/$name" --gpu-regions off lookdev --out "$out/$name-$file" --shots "$out/$file.toml" --size 1600x900 --spp 2)
        echo "$name $file exit $?"
    done
done
echo DONE
