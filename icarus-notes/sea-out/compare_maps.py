"""Compares the maps of sea_measure from before and after. Usage: compare_maps.py BEFORE AFTER"""

import sys
from collections import deque
from pathlib import Path


def cells(path):
    rows = path.read_text().split()
    return {(x, y) for y, row in enumerate(rows) for x, c in enumerate(row) if c == "#"}, len(rows)


def fields(marked, least=8):
    """Sizes of the connected fields of at least `least` samples."""
    left, sizes = set(marked), []
    while left:
        queue, size = deque([left.pop()]), 0
        while queue:
            x, y = queue.popleft()
            size += 1
            for dx in (-1, 0, 1):
                for dy in (-1, 0, 1):
                    near = (x + dx, y + dy)
                    if near in left:
                        left.remove(near)
                        queue.append(near)
        if size >= least:
            sizes.append(size)
    return sorted(sizes, reverse=True)


def farthest(a, b, side):
    """The greatest distance, in samples, from a cell of `a` to the nearest cell of `b`."""
    if not a:
        return 0
    if not b:
        return float("inf")
    seen, queue = {c: 0 for c in b}, deque(b)
    while queue:
        x, y = queue.popleft()
        for dx in (-1, 0, 1):
            for dy in (-1, 0, 1):
                near = (x + dx, y + dy)
                if 0 <= near[0] < side and 0 <= near[1] < side and near not in seen:
                    seen[near] = seen[(x, y)] + 1
                    queue.append(near)
    return max(seen[c] for c in a)


before, after = Path(sys.argv[1]), Path(sys.argv[2])
for path in sorted(before.glob("*.txt")):
    (a, side), (b, _) = cells(path), cells(after / path.name)
    share = lambda s: 100.0 * len(s) / side**2
    print(
        f"{path.stem}: {share(a):.2f}% -> {share(b):.2f}%, "
        f"fields {len(fields(a))} {fields(a)[:4]} -> {len(fields(b))} {fields(b)[:4]}, "
        f"changed {share(a ^ b):.2f}%, "
        f"farthest new {farthest(b, a, side)}, farthest lost {farthest(a, b, side)}"
    )
