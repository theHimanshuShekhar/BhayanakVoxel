#!/usr/bin/env bash
# Reads the log of a `cargo nextest run` ($1) and writes two lists: the tests whose process a signal
# killed (a crash: no check of theirs was judged) and the tests that failed a check. They go to the
# job's summary, and each crashed test is an error annotation too.
set -euo pipefail

# The status lines, without their colours, as "STATUS binary test". Nextest prints a failed test
# twice (as it ends and in the summary), so each is listed once.
rows=$(sed 's/\x1b\[[0-9;]*m//g' "$1" \
    | sed -nE 's/^ *(TRY [0-9]+ )?(FAIL|TIMEOUT|ABORT|SIG[A-Z]+) +\[[^]]*\] +(\([ 0-9]*\/[0-9]+\) +)?([^ ]+) +([^ ]+) *$/\2 \4 \5/p' \
    | sort -u)
crashed=$(grep -E '^(ABORT|SIG)' <<<"$rows" || true)
failed=$(grep -E '^(FAIL|TIMEOUT)' <<<"$rows" || true)

list() {
    echo "### $1"
    echo
    if [ -n "$2" ]; then sed 's/^\([^ ]*\) \(.*\)$/- `\2` (\1)/' <<<"$2"; else echo "None."; fi
    echo
}
{
    list "Crashed (killed by a signal)" "$crashed"
    list "Failed a check" "$failed"
} | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
if [ -n "$crashed" ]; then
    sed 's/^\([^ ]*\) \(.*\)$/::error title=Test crashed (\1)::\2/' <<<"$crashed"
fi
