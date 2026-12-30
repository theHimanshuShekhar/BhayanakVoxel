#!/usr/bin/env python3
"""Replay a CI log's test times under other ways of dividing the tests. Standard library only.

    python3 -I simulate.py RUN.log RUN-NEXTEST.toml [NEW-NEXTEST.toml] [--write-times FILE]

RUN.log is the text of `gh run view RUN_ID --log`. RUN-NEXTEST.toml is .config/nextest.toml at
the run's commit (it sets the order and the groups the run used).
The log is data: lines are matched with fixed patterns, and nothing in it is run.
"""

import heapq
import importlib.util
import pathlib
import random
import re
import sys
from collections import defaultdict, deque

_spec = importlib.util.spec_from_file_location("assign", pathlib.Path(__file__).with_name("assign.py"))
assign = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(assign)

SLOTS = assign.SLOTS
COUNTS = (10, 12, 13, 14)
# Colour codes are in the log either as the escape byte or as the two characters `^[`.
COLOUR = re.compile(r"(?:\x1b|\^\[)\[[0-9;]*m")
RESULT = re.compile(
    r"^\S+Z\s+(PASS|FAIL|LEAK|LEAK-FAIL|TIMEOUT|ABORT|SIG[A-Z]+)\s+\[\s*([0-9.]+)s\]"
    r"\s+\(\s*\d+/\d+\)\s+(\S+)\s+([A-Za-z0-9_:*]+)\s*$"
)
SUMMARY = re.compile(r"Summary \[\s*([0-9.]+)s\]\s+(\d+)(?:/\d+)? tests run")
JOB = re.compile(r"linux-tests \((\d+)/\d+\)")
WINDOWS_JOB = re.compile(r"windows-tests \(([^)]+)\)")


def read_log(path, jobs=JOB):
    """{job: {(binary, name): seconds}}, {job: (summary seconds, tests run)}."""
    tests, summary = defaultdict(dict), {}
    with open(path, encoding="utf-8", errors="replace") as file:
        for line in file:
            fields = line.split("\t", 2)
            if len(fields) != 3:
                continue
            job = jobs.search(fields[0])
            if not job:
                continue
            shard, text = job[1], COLOUR.sub("", fields[2].rstrip("\r\n"))
            result = RESULT.match(text)
            if result:
                tests[shard][result[3], result[4]] = float(result[2])
            elif found := SUMMARY.search(text):
                summary[shard] = (float(found[1]), int(found[2]))
    return tests, summary


# --- nextest's `hash:` partition: XXH64 of the test name, seed 0 ---

P1, P2, P3 = 0x9E3779B185EBCA87, 0xC2B2AE3D27D4EB4F, 0x165667B19E3779F9
P4, P5 = 0x85EBCA77C2B2AE63, 0x27D4EB2F165667C5
MASK = (1 << 64) - 1


def _rotate(value, bits):
    return ((value << bits) | (value >> (64 - bits))) & MASK


def _round(acc, lane):
    return (_rotate((acc + lane * P2) & MASK, 31) * P1) & MASK


def xxh64(data, seed=0):
    at, size = 0, len(data)
    if size >= 32:
        v = [(seed + P1 + P2) & MASK, (seed + P2) & MASK, seed, (seed - P1) & MASK]
        while at + 32 <= size:
            for i in range(4):
                v[i] = _round(v[i], int.from_bytes(data[at : at + 8], "little"))
                at += 8
        h = (_rotate(v[0], 1) + _rotate(v[1], 7) + _rotate(v[2], 12) + _rotate(v[3], 18)) & MASK
        for lane in v:
            h = ((h ^ _round(0, lane)) * P1 + P4) & MASK
    else:
        h = (seed + P5) & MASK
    h = (h + size) & MASK
    while at + 8 <= size:
        h ^= _round(0, int.from_bytes(data[at : at + 8], "little"))
        h = (_rotate(h, 27) * P1 + P4) & MASK
        at += 8
    if at + 4 <= size:
        h ^= (int.from_bytes(data[at : at + 4], "little") * P1) & MASK
        h = (_rotate(h, 23) * P2 + P3) & MASK
        at += 4
    while at < size:
        h ^= (data[at] * P5) & MASK
        h = (_rotate(h, 11) * P1) & MASK
        at += 1
    h = ((h ^ (h >> 33)) * P2) & MASK
    h = ((h ^ (h >> 29)) * P3) & MASK
    return h ^ (h >> 32)


# --- the ways to divide the tests; a test is (binary, name, seconds) ---


def binary_order(binary):
    """nextest's order of binary ids: by package, the library first, then kind and name."""
    package, _, rest = binary.partition("::")
    if not rest:
        return (package, 0, "", "")
    kind, slash, name = rest.partition("/")
    return (package, 2, kind, name) if slash else (package, 1, kind, "")


def listed(tests):
    return sorted(tests, key=lambda t: (binary_order(t[0]), t[1]))


def split_hash(tests, jobs, config):
    out = [[] for _ in range(jobs)]
    for test in tests:
        out[xxh64(test[1].encode()) % jobs].append(test)
    return out


def split_slice(tests, jobs, config):
    ordered = listed(tests)
    return [ordered[i::jobs] for i in range(jobs)]


def split_count(tests, jobs, config):
    out, seen = [[] for _ in range(jobs)], defaultdict(int)
    for test in listed(tests):
        out[seen[test[0]] % jobs].append(test)
        seen[test[0]] += 1
    return out


def split_time(tests, jobs, config):
    placed = assign.pack(assign.by_name(tests, config), jobs, config.group_limit)
    job_of = {name: j for j, names in enumerate(placed) for name in names}
    out = [[] for _ in range(jobs)]
    for test in tests:
        out[job_of[test[1]]].append(test)
    return out


# --- one job: 4 tests at once, the heavy-bench limit, nextest's queue order ---


def run_job(tests, config, longest_first=False, actual=None):
    """Seconds until the last test ends. A test whose group is full waits; later tests go ahead.

    The order comes from the recorded times in `tests`; `actual` replaces how long each then takes."""

    def key(test):
        priority = test[2] if longest_first else config.settings(test[0], test[1])[0]
        return (-priority, binary_order(test[0]), test[1])

    queue = deque(
        (actual[binary, name] if actual else seconds, config.settings(binary, name)[1])
        for binary, name, seconds in sorted(tests, key=key)
    )
    held, running = deque(), []
    now, free, heavy, order = 0.0, SLOTS, 0, 0
    while True:
        while free:
            if held and heavy < config.group_limit:
                seconds, is_heavy = held.popleft()
            elif queue:
                seconds, is_heavy = queue.popleft()
                if is_heavy and heavy >= config.group_limit:
                    held.append((seconds, is_heavy))
                    continue
            else:
                break
            heapq.heappush(running, (now + seconds, order, is_heavy))
            order, free, heavy = order + 1, free - 1, heavy + is_heavy
        if not running:
            return now
        now, _, was_heavy = heapq.heappop(running)
        free, heavy = free + 1, heavy - was_heavy


def measure(split, config, longest_first=False, actual=None):
    """Test time of each job. `actual` replaces the times after the division is made."""
    return [run_job(job, config, longest_first, actual) for job in split]


# --- what changed on main since the run: an estimate, from PR measurements ---


SCAN = r"::(" + "|".join(
    """every_kind_of_plant_grows_in_the_biomes_that_list_it a_plant_only_fills_air
    a_voxel_is_what_its_brick_says_in_the_bricks_with_plants snow_stays_off_a_leaf_that_a_neighbours_crown_is_over
    snow_lies_on_the_leaves_of_a_snowy_tree_that_nothing_of_it_covers
    the_crown_of_every_kind_of_tree_is_there_at_every_level_with_shapes
    a_brick_with_a_plant_in_it_has_the_reach_and_one_far_above_every_plant_has_none
    no_ancestor_of_a_brick_with_a_trees_voxel_is_called_air_at_any_level_with_any_plant_levels
    every_tree_kind_has_gaps_in_its_crown_at_every_level a_conifers_leader_is_covered_to_its_tip
    a_trunk_has_no_colour_step_between_levels moss_grows_on_trunks_in_wet_places_at_every_level
    a_broadleaf_trees_roots_flare_past_its_trunk jungle_trees_have_buttresses
    a_crowns_top_is_lighter_than_its_foot a_birchs_bricks_of_level_0_have_its_white_bark""".split()
) + r")$"


def after_changes(tests):
    """Scale the run's times by the CPU or observed ratios in the merged PRs. An inference."""
    times = {(b, n): s for b, n, s in tests}

    def take(pattern):
        found = [key for key in times if re.search(pattern, key[1])]
        return found, sum(times.pop(key) for key in found)

    def scale(pattern, factor):
        found = [key for key in times if re.search(pattern, key[1])]
        for key in found:
            times[key] *= factor
        return len(found)

    def merge(pattern, new_name, factor):
        found, total = take(pattern)
        if found:
            times[found[0][0], new_name] = total * factor
        return len(found)

    hits = {
        "#740 hardware rings": scale(r"the_hardware_follows_the_rings", 360 / 1715),
        "#740 glacier walk": scale(r"walking_on_a_glacier", 4254 / 4798),
        "#728 five offline flights": merge(
            r"^showcase::offline::tests::",
            "showcase::offline::tests::the_flights_over_one_test_planet",
            1216 / 5149,
        ),
        "#746 three quick-run tests": scale(
            r"an_update_is_told_by_its_kind_and_bytes|a_dig_with_nothing_in_reach|a_dig_the_server_would_turn_down",
            0.01,
        ),
        "#746 two stepped runs": merge(
            r"two_stepped_runs_of_one|^streaming_tests::the_incremental_hole_count",
            "bench::realtime::tests::the_incremental_hole_count_and_publish_counts",
            292.2 / 753.5,
        ),
        "#746 four stream checks": merge(
            r"^bench::stream::tests::",
            "bench::stream::tests::the_checks_of_the_shared_run",
            2463.4 / 5717,
        ),
        "#734 landscape checks": scale(
            r"^(every_biome_occurs|the_snowline_holds|a_seed_has_four)", 193 / 747
        ),
        "#734 sphere test": scale(r"a_shape_has_no_point_further_than_two_voxels", 488 / 556.5),
        "#734 sixteen scan checks": merge(SCAN, "planet::trees::tests::the_checks_of_the_shared_scan", 30.5 / 291),
        "#734 plain leaf band (removed)": len(take(r"every_tree_kinds_leaf_volume")[0]),
    }
    return [(b, n, s) for (b, n), s in times.items()], hits


# --- report ---


def table(title, header, rows):
    print(f"\n## {title}\n\n| {' | '.join(header)} |\n|{'---|' * len(header)}")
    for row in rows:
        print("| " + " | ".join(str(cell) for cell in row) + " |")


def minutes(seconds):
    return f"{seconds / 60:.1f}"


def floors(tests, config, jobs):
    total = sum(t[2] for t in tests)
    heavy = sum(t[2] for t in tests if config.settings(t[0], t[1])[1])
    return max(t[2] for t in tests), total / (SLOTS * jobs), heavy / (config.group_limit * jobs)


def compare(label, tests, config):
    ways = (
        ("hash (today)", split_hash, False),
        ("count", split_count, False),
        ("slice", split_slice, False),
        ("by time", split_time, False),
        ("by time, long tests start first", split_time, True),
    )
    rows = []
    for name, split, longest_first in ways:
        cells = [name]
        for jobs in COUNTS:
            cells.append(minutes(max(measure(split(tests, jobs, config), config, longest_first))))
        rows.append(cells)
    rows.append(["lower bound", *(minutes(max(floors(tests, config, n))) for n in COUNTS)])
    table(f"{label}: longest job, test minutes", ["way", *(f"{n} jobs" for n in COUNTS)], rows)
    heavy = [t for t in tests if config.settings(t[0], t[1])[1]]
    print(
        f"\n{len(tests)} tests, {sum(t[2] for t in tests):.0f} test-seconds in all, "
        f"{len(heavy)} of them in heavy-bench with {sum(t[2] for t in heavy):.0f} test-seconds."
    )


def windows(path, config):
    """The Windows jobs of the same run (not part of a pull request's CI)."""
    per_job, summary = read_log(path, WINDOWS_JOB)
    rows = []
    for job in sorted(per_job):
        tests = [(b, n, s) for (b, n), s in per_job[job].items()]
        top = max(tests, key=lambda t: t[2])
        rows.append(
            (job, len(tests), f"{summary[job][0]:.0f}", f"{run_job(tests, config):.0f}", f"{top[2]:.0f} `{top[1]}`")
        )
    table("Windows jobs", ["job", "tests", "real s", "model s", "longest test, s"], rows)
    tests = [(b, n, s) for job in per_job.values() for (b, n), s in job.items()]
    print(f"\n{len(tests)} tests, {sum(t[2] for t in tests):.0f} test-seconds.")
    rows = [
        (count, minutes(max(measure(split_time(tests, count, config), config))), minutes(max(floors(tests, config, count))))
        for count in (4, 6, 8)
    ]
    table("Windows divided by time: longest job, test minutes", ["jobs", "longest", "lower bound"], rows)


def main(argv):
    write_times = None
    if "--write-times" in argv:
        at = argv.index("--write-times")
        write_times, argv = argv[at + 1], argv[:at] + argv[at + 2 :]
    if len(argv) not in (3, 4):
        sys.exit(__doc__)
    per_job, summary = read_log(argv[1])
    per_job = {int(k): v for k, v in per_job.items()}
    summary = {int(k): v for k, v in summary.items()}
    ran = assign.Config(argv[2])
    new = assign.Config(argv[3]) if len(argv) == 4 else ran
    tests = [(b, n, s) for shard in sorted(per_job) for (b, n), s in per_job[shard].items()]
    jobs = len(per_job)
    assert xxh64(b"") == 0xEF46DB3751D8E999

    if write_times:
        with open(write_times, "w", encoding="utf-8", newline="\n") as file:
            for binary, name, seconds in listed(tests):
                file.write(f"{seconds}\t{binary}\t{name}\n")

    masked = sum(1 for _, n, _ in tests if "*" in n)
    wrong = sum(
        1 for shard in per_job for _, n in per_job[shard] if "*" not in n and xxh64(n.encode()) % jobs + 1 != shard
    )
    print(
        f"parsed {len(tests)} test results in {jobs} jobs ({masked} names masked by GitHub); "
        f"hash puts {wrong} of the others in another job than the log"
    )
    rows = []
    for shard in sorted(per_job):
        real, count = summary[shard]
        model = run_job([(b, n, s) for (b, n), s in per_job[shard].items()], ran)
        rows.append(
            (shard, len(per_job[shard]), count, f"{real:.0f}", f"{model:.0f}", f"{100 * (model - real) / real:+.1f}%")
        )
    table("Check: the model against the run", ["job", "parsed", "ran", "real s", "model s", "error"], rows)

    top = sorted(tests, key=lambda t: -t[2])[:25]
    table(
        "Longest tests",
        ["seconds", "heavy-bench", "binary", "test"],
        [(f"{s:.0f}", "yes" if ran.settings(b, n)[1] else "", b, n) for b, n, s in top],
    )

    compare("The run's times", tests, ran)
    later, hits = after_changes(tests)
    print("\ntests matched for each later change: " + ", ".join(f"{k}: {v}" for k, v in hits.items()))
    compare("Estimate after the later merges", later, new)
    table(
        "Tests over 15 minutes after the later merges",
        ["minutes", "test"],
        [(minutes(s), f"`{b}` {n}") for b, n, s in sorted(later, key=lambda t: -t[2]) if s > 900],
    )

    # What if the long tests were made cheaper? A test over the cap takes the cap; no other change.
    rows = []
    for cap in (15, 20):
        capped = [(b, n, min(s, cap * 60)) for b, n, s in later]
        ways = (("hash", split_hash, False), ("by time", split_time, False), ("by time, long first", split_time, True))
        for name, split, first in ways:
            cells = [f"{cap} min", name]
            for count in (*COUNTS, 16):
                cells.append(minutes(max(measure(split(capped, count, new), new, first))))
            rows.append(cells)
    table(
        "If no test took longer than the cap (hypothetical): longest job, test minutes",
        ["cap", "way", *(f"{n} jobs" for n in (*COUNTS, 16))],
        rows,
    )
    capped = [(b, n, min(s, 900)) for b, n, s in later]

    # Real times differ from the recorded ones.
    rows = []
    for spread in (0.1, 0.2, 0.4):
        cells = [f"±{spread:.0%}"]
        for count in (*COUNTS, 16):
            split, worst = split_time(capped, count, new), []
            for seed in range(10):
                rng = random.Random(seed)
                actual = {(b, n): s * rng.uniform(1 - spread, 1 + spread) for b, n, s in listed(capped)}
                worst.append(max(measure(split, new, True, actual)))
            cells.append(minutes(max(worst)))
        rows.append(cells)
    table(
        "By time, long first, 15 min cap, when real times differ (worst of 10 trials)",
        ["each test", *(f"{n} jobs" for n in (*COUNTS, 16))],
        rows,
    )

    # New tests are unknown to the times file and all go to the last job.
    rows = []
    for share in (0.01, 0.02, 0.05):
        cells = [f"{share:.0%}"]
        for count in (*COUNTS, 16):
            worst = []
            for seed in range(10):
                unknown = set(random.Random(seed).sample(sorted({t[1] for t in capped}), int(share * len(capped))))
                split = split_time([t for t in capped if t[1] not in unknown], count, new)
                split[-1] += [t for t in capped if t[1] in unknown]
                worst.append(max(measure(split, new, True)))
            cells.append(minutes(max(worst)))
        rows.append(cells)
    table(
        "By time, long first, 15 min cap, when some tests are not in the times file (worst of 10)",
        ["unknown", *(f"{n} jobs" for n in (*COUNTS, 16))],
        rows,
    )

    # The test time all jobs have, against the test time there is.
    total = sum(t[2] for t in later)
    rows = []
    for count in (*COUNTS, 16):
        has = count * SLOTS * 25 * 60
        rows.append((count, f"{has:,}", f"{max(0, 1 - has / total):.0%}"))
    table(
        f"Test-seconds after the later merges: {total:,.0f}. Cut needed for 25 test minutes",
        ["jobs", "test-seconds the jobs hold", "cut needed"],
        rows,
    )
    windows(argv[1], ran)

    placed = assign.pack(assign.by_name(tests, ran), 14, ran.group_limit)
    biggest = max(sum(len(a) + 1 for a in assign.arguments(placed, j)) for j in range(1, 15))
    names = sorted(t[1] for t in tests)
    every = [assign.arguments(placed, j) for j in range(1, 15)]
    skipped = {a for a in every[-1] if a not in ("--exact", "--skip")}
    listed_once = sorted(a for job in every[:-1] for a in job[1:])
    assert listed_once == sorted(skipped) and skipped <= set(names)
    print(f"\n14 jobs: {len(skipped)} names listed once, {len(set(names) - skipped)} left to the last job;")
    print(f"largest argument list {biggest} bytes (Linux allows about 2 MB in all, Windows 32,767 characters).")


if __name__ == "__main__":
    main(sys.argv)
