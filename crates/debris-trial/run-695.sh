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
out=target/debris_695${JOBS:+_job}.txt
note=target/debris_695/note.txt
bin=target/release/debris-trial
mkdir -p target/debris_695
# JOBS=1 runs part 1 only, into target/debris_695_job.txt.
# BUILT=1 skips the build, for a caller that has built already and now holds the lock for itself.
[ -n "${BUILT:-}" ] || cargo build --release -p debris-trial -j 2 || exit 1

load() { cut -d' ' -f1-3 /proc/loadavg; }

: >"$out"
{
	echo "# $(date -Is), commit $(git rev-parse --short HEAD), $(nproc) logical CPUs open, nice $(nice)"
	free -g | sed -n 1,2p
	echo "load $(load)"
} | tee -a "$out"

# run <limit in seconds> <command words for the trial...>
# A run with other builds or tests beside it is marked and made again, up to 3 times.
run() {
	local limit=$1 try status watcher
	shift
	for try in 1 2 3; do
		printf '\n## %s%s (limit %s s, try %s, started %s, load %s)\n' "$*" \
			"${BHAYANAK_THREADS:+, BHAYANAK_THREADS=$BHAYANAK_THREADS}" "$limit" "$try" "$(date +%T)" "$(load)" | tee -a "$out"
		rm -f "$note"
		python3 crates/debris-trial/watch-695.py $$ "$note" &
		watcher=$!
		timeout "$limit" "$bin" "$@" 2>&1 | tee -a "$out"
		status=${PIPESTATUS[0]}
		kill "$watcher"
		wait "$watcher"
		echo "load after: $(load); $(cat "$note" 2>/dev/null)" | tee -a "$out"
		[ "$status" = 0 ] || echo "STOPPED: exit $status (124 is the time limit)" | tee -a "$out"
		grep -q MARKED "$note" 2>/dev/null || return
	done
}

# 1. Can a giant be cut loose without a stall? With all threads, then with 1 worker.
for _ in 1 2 3; do run 300 job giant; done
for _ in 1 2 3; do run 400 job giant 1; done
for which in lone forest; do
	run 120 job "$which"
	run 120 job "$which" 1
done

[ -z "${JOBS:-}" ] || { echo "done $(date +%T), load $(load)" | tee -a "$out"; exit 0; }

# 2. Which collision shape?
run 600 shapes giant
run 300 shapes lone
run 300 shapes forest
run 500 ten

# 3. The trees that a plain flood fill holds.
run 600 held695 100

# 4. The generator: the new method against the old, and the same Voxels (the giant too), with all
# threads and with 1.
for which in lone forest giant; do
	run 600 generator "$which" old
	# The trial's own limit: the dev box's load manager overrides `taskset`.
	BHAYANAK_THREADS=1 run 600 generator "$which" old
done

# 5. How far the ground's height-map is from the real ground.
for which in lone forest giant; do run 200 field "$which"; done

echo "done $(date +%T), load $(load)" | tee -a "$out"
