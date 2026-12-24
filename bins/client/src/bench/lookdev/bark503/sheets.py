"""Puts the pictures of `client lookdev bark503 --out OUT/raw` into lettered option sheets (#503).

usage: uv run --no-project --with pillow python -I sheets.py OUT
"""

import pathlib
import sys

from PIL import Image, ImageDraw, ImageFont

OUT = pathlib.Path(sys.argv[1])
RAW = OUT / "raw"
PAD = 8
SIDE = 250
BACK, INK, DIM = (22, 23, 26), (235, 235, 235), (165, 165, 170)


def font(size, bold=False):
    name = "DejaVuSans-Bold.ttf" if bold else "DejaVuSans.ttf"
    try:
        return ImageFont.truetype(name, size)
    except OSError:
        return ImageFont.load_default(size)


def wrap(draw, text, face, width):
    lines, line = [], ""
    for word in text.split():
        longer = f"{line} {word}".strip()
        if draw.textlength(longer, font=face) > width and line:
            lines.append(line)
            line = word
        else:
            line = longer
    return lines + [line]


def sheet(name, title, columns, rows):
    """`rows` is (letter, what it is, one picture name a column, or None for an empty cell)."""
    pictures = [
        [Image.open(RAW / f"{p}.png").convert("RGB") if p else None for p in row[2]] for row in rows
    ]
    w, h = pictures[0][0].size
    head = 70
    width = SIDE + len(columns) * (w + PAD)
    sheet = Image.new("RGB", (width, head + len(rows) * (h + PAD)), BACK)
    draw = ImageDraw.Draw(sheet)
    draw.text((PAD, PAD), title, font=font(22, True), fill=INK)
    for i, column in enumerate(columns):
        draw.text((SIDE + i * (w + PAD), 44), column, font=font(16), fill=DIM)
    for j, ((letter, what, _), row) in enumerate(zip(rows, pictures)):
        y = head + j * (h + PAD)
        draw.text((PAD, y + 4), letter, font=font(46, True), fill=INK)
        for k, line in enumerate(wrap(draw, what, font(16), SIDE - 3 * PAD)):
            draw.text((PAD, y + 66 + 22 * k), line, font=font(16), fill=DIM)
        for i, picture in enumerate(row):
            if picture is None:
                continue
            sheet.paste(picture, (SIDE + i * (w + PAD), y))
    sheet.save(OUT / f"{name}.png")


BARK = {
    "smooth": (
        "Smooth bark: birch and beech (0.45 m trunk)",
        [
            "Birch: white with short black dashes, a dark broken foot",
            "Birch / aspen: eye-shaped branch scars with raised brows",
            "Beech: smooth grey, soft folds, lichen blotches",
        ],
    ),
    "ridged": (
        "Ridged bark: oak (0.7 m trunk)",
        [
            "Long wandering furrows between broad ridges",
            "Woven net: two families of slanting furrows, diamond ridges",
            "Blocks: furrows with cross cracks",
        ],
    ),
    "plated": (
        "Plated bark: pine, spruce, redwood (0.6 m trunk)",
        [
            "Pine: tall plates, grey, brown and orange, dark grooves",
            "Spruce: small lifted scales in offset rows",
            "Redwood: deep furrows, long red fibres",
        ],
    ),
    "peeling": (
        "Peeling bark (0.6 m trunk)",
        [
            "Plane / sycamore: cream, green and brown patches",
            "Gum: pale trunk with hanging strips and curled ends",
            "Cherry: red-brown, horizontal bands and tan curls",
        ],
    ),
    "palm": (
        "Palm trunks (0.4 m)",
        [
            "Close rings every 15 cm",
            "Flared segments every 30 cm (coconut)",
            "Diamond stubs of old fronds (date palm)",
        ],
    ),
    "jungle": (
        "Jungle trunks (0.8 m, low buttress ridges)",
        [
            "Smooth pale, patched with lichen and dark",
            "Flaking: orange and green-grey flakes",
            "Strangler vines and moss",
        ],
    ),
}


def have(*names):
    return all((RAW / f"{n}.png").exists() for n in names)


def main():
    for plan, (title, texts) in BARK.items():
        rows = [
            (
                letter,
                text,
                [
                    f"bark-{plan}-{letter}-shape-noon",
                    f"bark-{plan}-{letter}-colour-noon",
                    f"bark-{plan}-{letter}-both-noon",
                    f"bark-{plan}-{letter}-both-golden",
                ],
            )
            for letter, text in zip("ABC", texts)
        ]
        today = f"bark-{plan}-0-today"
        rows.append(
            (
                "today",
                "What the game has: a plain trunk of `bark`, at noon and golden hour",
                [None, None, f"{today}-noon", f"{today}-golden"],
            )
        )
        if all(have(*filter(None, r[2])) for r in rows):
            sheet(f"bark-{plan}", title, ["shape only", "colour only", "both", "both, golden hour"], rows)

    rows = [
        (letter, text, [f"moss-{letter}-oak-noon", f"moss-{letter}-oak-golden", f"moss-{letter}-beech-noon"])
        for letter, text in zip(
            "ABC",
            [
                "No moss",
                "A skirt round the foot, 0.2 to 1 m high",
                "Cushions up one side, lichen on the ridges beside them",
            ],
        )
    ]
    if all(have(*r[2]) for r in rows):
        sheet("moss", "Moss on bark", ["oak, noon", "oak, golden hour", "beech, noon"], rows)

    roots = {
        "flare": (
            "Roots: the flare at the foot",
            ["Even flare", "Five toes", "Small flare and snaking surface roots"],
        ),
        "buttress": (
            "Roots: buttresses (jungle)",
            ["Four tall thin planks (2 m)", "Seven low thick ones (0.9 m)", "Five wavy planks (1.4 m)"],
        ),
        "rock": (
            "Roots over rock",
            [
                "Thick cords hugging the boulder down to the soil",
                "A web of thin roots, grafted where they meet",
                "Four massive roots sunk into cracks of the rock",
            ],
        ),
    }
    for kind, (title, texts) in roots.items():
        rows = [
            (letter, text, [f"roots-{kind}-{letter}-noon", f"roots-{kind}-{letter}-golden"])
            for letter, text in zip("ABC", texts)
        ]
        if all(have(*r[2]) for r in rows):
            sheet(f"roots-{kind}", title, ["noon", "golden hour"], rows)

    rows = [
        (
            letter,
            text,
            [f"leaf-{letter}-one-noon", f"leaf-{letter}-one-golden", f"leaf-{letter}-grove-noon", f"leaf-{letter}-grove-golden"],
        )
        for letter, text in zip(
            "ABC",
            [
                "One shade a tree, from the three broadleaf greens (as the generator does today)",
                "A shade a clump, one step either side of the tree's own",
                "As B, plus gold-green on the sunlit top, deep green low and inside, pale undersides",
            ],
        )
    ]
    if all(have(*r[2]) for r in rows):
        sheet("leaves", "Leaf shades", ["one tree, noon", "one tree, golden hour", "neighbours, noon", "neighbours, golden hour"], rows)
        # The same crowns from near: the middle of each lone tree, twice the size.
        close = []
        for letter, text, names in rows:
            pictures = []
            for light in ("noon", "golden"):
                name = f"leaf-{letter}-close-{light}"
                tree = Image.open(RAW / f"leaf-{letter}-one-{light}.png")
                tree.crop((130, 90, 390, 285)).resize((520, 390), Image.NEAREST).save(RAW / f"{name}.png")
                pictures.append(name)
            close.append((letter, text, pictures))
        sheet("leaves-close", "Leaf shades, the crown from near", ["noon", "golden hour"], close)

    woods = {
        "A": ("one Material a kind", ["spruce", "maple", "beech", "birch", "pine", "larch", "cherry", "oak", "dead"]),
        "B": ("five main tones shared by all kinds", ["pale", "wood", "red", "dark", "grey"]),
        "C": ("the five of B and nine more for builders (14 main tones)", ["white", "straw", "amber", "red", "rose", "umber", "ebony", "olive", "silver"]),
    }
    spoken = {
        "C": {"red": "deep red"},
        "B": {
            "pale": "pale: spruce, maple, poplar, beech",
            "wood": "wood (today): birch, pine, larch, oak",
            "red": "red: cherry, redwood",
            "dark": "dark: old oak, heartwood",
            "grey": "grey: dead wood",
        }
    }
    for light, said in (("noon", "noon"), ("golden", "golden hour")):
        lines = []
        for letter, (text, names) in woods.items():
            names = [(f"wood-{letter}-{n}-{light}", spoken.get(letter, {}).get(n, n)) for n in names]
            if letter == "C":
                names = [(f"wood-B-{n}-{light}", f"{n} (from B)") for n in woods["B"][1]] + names
            lines.append((letter, text, names))
        if not all(have(*[p for p, _ in line[2]]) for line in lines):
            continue
        across = 5
        w, h = Image.open(RAW / f"{lines[0][2][0][0]}.png").size
        cell = h + 28 + PAD
        height = 50 + sum(36 + ((len(n) + across - 1) // across) * cell for _, _, n in lines)
        image = Image.new("RGB", (across * (w + PAD) + PAD, height), BACK)
        draw = ImageDraw.Draw(image)
        draw.text((PAD, PAD), f"Cut wood: the builders' palette, {said}", font=font(22, True), fill=INK)
        y = 50
        for letter, text, names in lines:
            draw.text((PAD, y), f"{letter}   {text}", font=font(20, True), fill=INK)
            y += 36
            for i, (picture, label) in enumerate(names):
                x = PAD + (i % across) * (w + PAD)
                top = y + (i // across) * cell
                image.paste(Image.open(RAW / f"{picture}.png").convert("RGB"), (x, top))
                draw.text((x + 2, top + h + 4), label, font=font(15), fill=DIM)
            y += ((len(names) + across - 1) // across) * cell
        image.save(OUT / f"wood-{light}.png")


main()
