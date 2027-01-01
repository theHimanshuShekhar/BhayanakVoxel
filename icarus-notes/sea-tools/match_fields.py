"""For each field of one map, says how many samples the other map has on it. Usage: BEFORE AFTER"""

import sys
from collections import deque
from pathlib import Path


def cells(path):
    rows = path.read_text().split()
    return {(x, y) for y, row in enumerate(rows) for x, c in enumerate(row) if c == "#"}


def fields(marked, least=8):
    left, out = set(marked), []
    while left:
        start = left.pop()
        queue, field = deque([start]), [start]
        while queue:
            x, y = queue.popleft()
            for dx in (-1, 0, 1):
                for dy in (-1, 0, 1):
                    near = (x + dx, y + dy)
                    if near in left:
                        left.remove(near)
                        queue.append(near)
                        field.append(near)
        if len(field) >= least:
            out.append(field)
    return sorted(out, key=len, reverse=True)


def around(marked, by):
    return {(x + dx, y + dy) for x, y in marked for dx in range(-by, by + 1) for dy in range(-by, by + 1)}


before, after = Path(sys.argv[1]), Path(sys.argv[2])
for path in sorted(before.glob("reef_*.txt")):
    a, b = cells(path), cells(after / path.name)
    for name, mine, other in (("gone", a, b), ("new", b, a)):
        near = around(other, 2)
        shares = [(len(f), sum(c in near for c in f) / len(f)) for f in fields(mine)]
        weak = [(n, round(s, 2)) for n, s in shares if s < 0.5]
        print(f"{path.stem} {name}: {len(weak)} of {len(shares)} fields under half covered: {weak}")

a, b = cells(before / "reef_5.txt"), cells(after / "reef_5.txt")
near = around(b, 2)
for f in fields(a):
    if sum(c in near for c in f) / len(f) < 0.5:
        xs, ys = [x for x, _ in f], [y for _, y in f]
        shares = {}
        for where in (before, after):
            for level in (0, 3, 4, 5, 6):
                m = cells(where / f"reef_{level}.txt")
                shares[f"{where.name}{level}"] = round(sum(c in m for c in f) / len(f), 2)
        print(len(f), "at", (min(xs), min(ys), max(xs), max(ys)), shares)
