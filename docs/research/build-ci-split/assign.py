#!/usr/bin/env python3
"""Divide tests between CI jobs by recorded time. Standard library only.

    python3 assign.py TIMES.tsv NEXTEST.toml JOB JOBS > args.txt
    mapfile -t args < args.txt
    cargo nextest run --workspace -E "$filterset" -- "${args[@]}"

TIMES.tsv has one test per line: seconds, binary id, test name, separated by tabs.

Every test runs exactly once, whatever TIMES.tsv holds:
  * jobs 1 to JOBS-1 run a list of exact test names;
  * job JOBS runs every test whose name is in none of those lists (`--skip`).
So a new or renamed test goes to the last job, and a removed test matches nothing.
The unit is the test *name*: nextest matches `--exact` and `--skip` on the name alone.
All jobs of one run must read the same TIMES.tsv: keep it in the repository.
"""

import re
import sys
import tomllib

SLOTS = 4  # tests at once on a 4-processor runner
HEAVY = "heavy-bench"
RESERVE = 180  # seconds of test time kept free in the last job, for tests with no recorded time
TERM = re.compile(r"(?:test\(~(?P<sub>[^()]+)\)|binary_id\((?P<bin>[^()]+)\))")


class Config:
    """The parts of .config/nextest.toml that change the order and overlap of tests."""

    def __init__(self, path):
        with open(path, "rb") as file:
            data = tomllib.load(file)
        self.group_limit = data["test-groups"][HEAVY]["max-threads"]
        self.rules = []
        for override in data["profile"]["default"]["overrides"]:
            terms = []
            for part in override["filter"].split("|"):
                match = TERM.fullmatch(part.strip())
                if not match:
                    raise ValueError(f"filter term not understood: {part.strip()!r}")
                terms.append((match["sub"], match["bin"]))
            self.rules.append((terms, override.get("priority"), override.get("test-group")))

    def settings(self, binary, name):
        """(priority, is in heavy-bench): the first matching override that sets each wins."""
        priority, group = None, None
        for terms, rule_priority, rule_group in self.rules:
            if any((sub and sub in name) or (whole and whole == binary) for sub, whole in terms):
                priority = rule_priority if priority is None else priority
                group = rule_group if group is None else group
        return priority or 0, group == HEAVY


def estimate(total, heavy, longest, limit):
    """A lower bound on one job's test time."""
    return max(total / SLOTS, heavy / limit, longest)


def pack(units, jobs, limit, reserve=RESERVE):
    """Longest first, each to the job it lengthens least. units: (key, seconds, heavy seconds, longest)."""
    loads = [[0.0, 0.0, 0.0] for _ in range(jobs)]
    placed = [[] for _ in range(jobs)]
    loads[-1][0] = reserve * SLOTS
    # No division can beat this. Jobs that stay under it are equally good, so fill the emptiest.
    floor = estimate(
        sum(u[1] for u in units) / jobs, sum(u[2] for u in units) / jobs, max(u[3] for u in units), limit
    )
    for key, seconds, heavy, longest in sorted(units, key=lambda u: (-u[1], u[0])):
        def cost(j):
            total, group, top = loads[j]
            return max(floor, estimate(total + seconds, group + heavy, max(top, longest), limit)), total, j

        best = min(range(jobs), key=cost)
        loads[best] = [loads[best][0] + seconds, loads[best][1] + heavy, max(loads[best][2], longest)]
        placed[best].append(key)
    return placed


def by_name(tests, config):
    """Group (binary, name, seconds) by name into the units that pack() takes."""
    units = {}
    for binary, name, seconds in tests:
        heavy = config.settings(binary, name)[1]
        total, group, longest = units.get(name, (0.0, 0.0, 0.0))
        units[name] = (total + seconds, group + seconds * heavy, max(longest, seconds))
    return [(name, *values) for name, values in units.items()]


def arguments(placed, job):
    """The test binary arguments for job 1..len(placed)."""
    if job < len(placed):
        if not placed[job - 1]:
            # `--exact` with no name would run everything.
            raise ValueError(f"job {job} has no tests: use fewer jobs")
        return ["--exact", *sorted(placed[job - 1])]
    out = ["--exact"]
    for name in sorted(name for names in placed[:-1] for name in names):
        out += ["--skip", name]
    return out


def read_times(path):
    tests = []
    with open(path, encoding="utf-8") as file:
        for line in file:
            if line.strip() and not line.startswith("#"):
                seconds, binary, name = line.rstrip("\n").split("\t")
                tests.append((binary, name, float(seconds)))
    return tests


def main(argv):
    if len(argv) != 5:
        sys.exit("usage: assign.py TIMES.tsv NEXTEST.toml JOB JOBS")
    times, config, job, jobs = argv[1], Config(argv[2]), int(argv[3]), int(argv[4])
    if not 1 <= job <= jobs:
        sys.exit("JOB must be between 1 and JOBS")
    placed = pack(by_name(read_times(times), config), jobs, config.group_limit)
    print("\n".join(arguments(placed, job)))


if __name__ == "__main__":
    main(sys.argv)
