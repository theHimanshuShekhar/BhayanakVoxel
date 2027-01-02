#!/usr/bin/env python3
"""Watches for other work on the machine during one run of `run-695.sh`.

watch-695.py <pid of the run script> <file for the note>

Every second it adds up the CPU time of the processes that the script did not start. On SIGTERM it
writes what it saw. The line starts with MARKED when a build or a test ran, when other work took
more than one CPU on average, or when the trial's CPUs changed under it.
"""
import os
import signal
import sys
import time

root, note = int(sys.argv[1]), sys.argv[2]
HZ = os.sysconf("SC_CLK_TCK")
BUILD = ("rustc", "cargo", "clippy-driver", "rustdoc", "rust-lld", "ld.lld", "mold", "cargo-nextest")
stop = False


def end(*_):
    global stop
    stop = True


def processes():
    out = {}
    for d in os.listdir("/proc"):
        if not d.isdigit():
            continue
        try:
            with open(f"/proc/{d}/stat") as f:
                s = f.read()
        except OSError:
            continue
        rest = s[s.rindex(")") + 2:].split()
        name = s[s.index("(") + 1:s.rindex(")")]
        out[int(d)] = (name, int(rest[1]), (int(rest[11]) + int(rest[12])) / HZ)
    return out


def own(pid, ps):
    while pid in ps:
        if pid == root:
            return True
        pid = ps[pid][1]
    return False


def command(pid):
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as f:
            return f.read().split(b"\0")[0].decode(errors="replace")
    except OSError:
        return ""


signal.signal(signal.SIGTERM, end)
before, then = processes(), time.monotonic()
begin, other, builds, cpus, samples = then, 0.0, {}, set(), 0
while not stop:
    time.sleep(1)
    ps, now = processes(), time.monotonic()
    for pid, (name, _, cpu) in ps.items():
        used = cpu - before.get(pid, (None, None, cpu))[2]
        if own(pid, ps):
            if name.startswith("debris"):
                try:
                    cpus.add(len(os.sched_getaffinity(pid)))
                except OSError:
                    pass
            continue
        other += used
        # A test binary lives in `deps`.
        if used > 0.1 * (now - then) and (name in BUILD or "/deps/" in command(pid)):
            builds[name] = builds.get(name, 0) + 1
    before, then, samples = ps, now, samples + 1
mean = other / max(then - begin, 1e-3)
bad = bool(builds) or mean > 1.0 or len(cpus) > 1
seen = ", ".join(f"{n} in {c} s" for n, c in sorted(builds.items())) or "none"
with open(note, "w") as f:
    f.write(
        f"{'MARKED: ' if bad else ''}other work: {mean:.2f} CPUs on average; builds or tests: {seen}; "
        f"CPUs open to the trial: {'/'.join(map(str, sorted(cpus))) or '?'} ({samples} looks)\n"
    )
