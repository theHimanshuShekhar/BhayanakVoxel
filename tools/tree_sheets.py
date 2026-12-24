#!/usr/bin/env python3
"""PROTOTYPE (#502), not to be merged: put the pictures of `tree_shapes` on sheets.

    uv run --with pillow python tools/tree_sheets.py CELLS_DIR OUT_DIR

One sheet per kind (ages against crowding, then 50 m, from below and 500 m) and one overview of
every kind grown, both rows at one scale.
"""

import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

NAMES = [
    "oak", "maple", "birch", "willow", "poplar", "cherry", "pine", "spruce", "larch",
    "swamp cypress", "redwood", "umbrella acacia", "baobab", "jungle tree", "jungle giant",
    "palm", "fir", "beech", "column cypress", "small jungle tree", "mangrove",
]
AGES = ["young", "grown", "old"]
AGE_LABELS = {"young": "young", "grown": "grown", "old": "very old"}
CROWDS = ["open", "edge", "forest"]
CROWD_LABELS = {"open": "in the open", "edge": "at a forest edge (open to the right)",
                "forest": "in a forest"}
FONTS = Path("/usr/share/fonts/truetype/dejavu")
INK, PAPER = (24, 24, 24), (255, 255, 255)
WIDTH, CELL, GAP = 2000, 460, 8


def font(size, bold=False):
    name = "DejaVuSans-Bold.ttf" if bold else "DejaVuSans.ttf"
    return ImageFont.truetype(str(FONTS / name), size)


def slug(kind):
    return f"{kind:02}-{NAMES[kind].replace(' ', '-')}"


def sizes(cells, kind):
    out = {}
    for line in (cells / f"k{kind:02}-sizes.txt").read_text().split("\n"):
        if line:
            age, crowd, h, w, trunk, foot = line.split()
            out[age, crowd] = (float(h), float(w), float(trunk), float(foot))
    return out


def labelled(image, text):
    """The picture with a line of words above it."""
    out = Image.new("RGB", (image.width, image.height + 30), PAPER)
    ImageDraw.Draw(out).text((2, 3), text, fill=INK, font=font(18))
    out.paste(image, (0, 30))
    return out


def row(images):
    width = sum(i.width for i in images) + GAP * (len(images) - 1)
    out = Image.new("RGB", (width, max(i.height for i in images)), PAPER)
    x = 0
    for image in images:
        out.paste(image, (x, 0))
        x += image.width + GAP
    return out


def fit(image, height):
    return image.resize((round(image.width * height / image.height), height), Image.LANCZOS)


def sheet(cells, kind):
    numbers = sizes(cells, kind)
    rows = []
    for age in AGES:
        images = []
        for crowd in CROWDS:
            h, w, trunk, foot = numbers[age, crowd]
            image = fit(Image.open(cells / f"k{kind:02}-{age}-{crowd}.png").convert("RGB"), CELL)
            text = f"{AGE_LABELS[age]}, {CROWD_LABELS[crowd]}" if age == "grown" else \
                f"{AGE_LABELS[age]}, {crowd}"
            draw = ImageDraw.Draw(image)
            draw.text((8, 6), f"{h:.0f} m tall, {w:.0f} m wide\ntrunk {trunk:.2f} m, "
                      f"crown from {foot:.0f} m", fill=INK, font=font(14))
            images.append(labelled(image, text))
        rows.append(row(images))
    near = Image.open(cells / f"k{kind:02}-near.png").convert("RGB")
    below = Image.open(cells / f"k{kind:02}-below.png").convert("RGB")
    near = labelled(fit(near, 710), "from 50 m: forest, its edge, lone trees")
    below = labelled(fit(below, 710), "grown, looking up from under the crown")
    rows.append(row([near, below]))
    far = Image.open(cells / f"k{kind:02}-far.png").convert("RGB")
    far = far.resize((far.width // 2, far.height // 2), Image.LANCZOS)
    rows.append(labelled(far, "from 500 m, at the pixel size of a 1080p screen"))
    width = max(max(r.width for r in rows) + 2 * GAP, WIDTH)
    height = 56 + sum(r.height + GAP for r in rows)
    out = Image.new("RGB", (width, height), PAPER)
    ImageDraw.Draw(out).text(
        (GAP, 10), f"{NAMES[kind]}   (the red figure is 1.8 m)", fill=INK, font=font(30, True))
    y = 56
    for r in rows:
        out.paste(r, ((width - r.width) // 2, y))
        y += r.height + GAP
    return out


def overview(cells):
    rows = []
    for n in (0, 1):
        image = Image.open(cells / f"overview{n}.png").convert("RGB")
        marks = [line.split(" ", 1) for line in
                 (cells / f"overview{n}.txt").read_text().split("\n") if line]
        out = Image.new("RGB", (image.width, image.height + 60), PAPER)
        out.paste(image, (0, 0))
        draw = ImageDraw.Draw(out)
        for i, (at, name) in enumerate(marks):
            x = float(at) * image.width
            words = name.strip()
            length = draw.textlength(words, font=font(16))
            left = min(max(x - length / 2, 2), image.width - length - 2)
            draw.text((left, image.height + 6 + 22 * (i % 2)), words, fill=INK, font=font(16))
        rows.append(out)
    width = max(r.width for r in rows)
    out = Image.new("RGB", (width, 56 + sum(r.height + GAP for r in rows)), PAPER)
    ImageDraw.Draw(out).text(
        (GAP, 10), "every kind, grown, in the open, at one scale (the red figure is 1.8 m)",
        fill=INK, font=font(28, True))
    y = 56
    for r in rows:
        out.paste(r, (0, y))
        y += r.height + GAP
    return out


def main():
    cells, out = Path(sys.argv[1]), Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    for kind in range(len(NAMES)):
        sheet(cells, kind).save(out / f"{slug(kind)}.png", optimize=True)
    overview(cells).save(out / "overview.png", optimize=True)


if __name__ == "__main__":
    main()
