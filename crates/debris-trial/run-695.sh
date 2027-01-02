#!/usr/bin/env bash
# The whole #695 trial, most important answers first. Each result goes to target/debris_695.txt as
# soon as it is there; pictures go to target/debris_695/. Run on a quiet machine:
#
#   flock -x /tmp/bvx-timing.lock crates/debris-trial/run-695.sh
#
# The script takes no lock itself. To leave the shared world map alone, put a copy of it in
# target/trial-cache (used when it is there), or set BHAYANAK_CACHE_DIR. Each run ends with the
# threads that it really used; BHAYANAK_THREADS=N holds the whole set to N.
set -u
cd "$(dirname "$0")/../.." || exit 1
if [ -z "${BHAYANAK_CACHE_DIR:-}" ] && [ -d target/trial-cache ]; then
	export BHAYANAK_CACHE_DIR="$PWD/target/trial-cache"
fi
out=target/debris_695.txt
bin=target/release/debris-trial
mkdir -p target/debris_695
cargo build --release -p debris-trial -j 2 || exit 1

: >"$out"
{
	echo "# $(date -Is), commit $(git rev-parse --short HEAD), $(nproc) logical CPUs"
	free -g | sed -n 1,2p
	uptime
} | tee -a "$out"

# run <limit in seconds> <command words for the trial...>
run() {
	local limit=$1
	shift
	printf '\n## %s (limit %s s, started %s)\n' "$*" "$limit" "$(date +%T)" | tee -a "$out"
	timeout "$limit" "$bin" "$@" 2>&1 | tee -a "$out"
	local status=${PIPESTATUS[0]}
	[ "$status" = 0 ] || echo "STOPPED: exit $status (124 is the time limit)" | tee -a "$out"
}

# 1. Can a giant be cut loose without a stall?
for _ in 1 2 3; do run 300 job giant; done
run 400 job giant 1
run 120 job lone
run 120 job forest

# 2. Which collision shape?
run 600 shapes giant
run 300 shapes lone
run 300 shapes forest
run 500 ten

# 3. The trees that a plain flood fill holds.
run 600 held695 100

# 4. The generator: the new method against the old, and the same Voxels (the giant too).
run 120 generator lone old
run 120 generator forest old
run 600 generator giant old
for which in lone forest giant; do
	printf '\n## one CPU: generator %s\n' "$which" | tee -a "$out"
	# The trial's own limit: the dev box's load manager overrides `taskset`.
	BHAYANAK_THREADS=1 timeout 600 "$bin" generator "$which" old 2>&1 | tee -a "$out"
done

# 5. How far the ground's height-map is from the real ground.
for which in lone forest giant; do run 200 field "$which"; done

echo "done $(date +%T)" | tee -a "$out"
