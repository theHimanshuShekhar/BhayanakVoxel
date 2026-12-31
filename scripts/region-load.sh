#!/usr/bin/env bash
# The loading of the near ground with `--region-jobs` off and on (#768): at Spawn and at a coast,
# each in turn, one process a load. Usage: scripts/region-load.sh [runs] (3 by default).
set -euo pipefail
cd "$(dirname "$0")/.."
runs=${1:-3}
cargo build --release -p client
client=${CARGO_TARGET_DIR:-target}/release/client
for place in spawn coast; do
    for run in $(seq "$runs"); do
        for switch in "" --region-jobs; do
            echo "== $place, run $run, ${switch:-off}"
            "$client" bench --load-near "$place" $switch | grep '^LOAD'
        done
    done
done
