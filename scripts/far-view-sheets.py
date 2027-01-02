"""Sheets, crops and clips of the #790 step-1 pictures (throwaway).

usage: python scripts/far-view-sheets.py stills OUT RESULTS VIEW...
       python scripts/far-view-sheets.py clip OUT RESULTS VIEW

OUT is the far-view-out folder, VIEW is forest, mountains, grove or coast. A sheet shows today (left)
and step 1 (right). A crop is 1280 x 1440 pixels of each at full size, where the most of the picture
is 500 m to 3 km away (from noon-distance.png, which the tool writes: 20 m a grey step, 255 sky).
"""
import pathlib
import subprocess
import sys

from PIL import Image, ImageChops, ImageDraw, ImageFont

SIDES = (("today", "TODAY"), ("step-1", "STEP 1 (2 px from 500 m)"))
NEAR, FAR = 500 // 20, 3000 // 20  # grey steps of noon-distance.png
GAP = 8


def font(size):
    try:
        return ImageFont.truetype("C:/Windows/Fonts/segoeuib.ttf", size)
    except OSError:
        return ImageFont.load_default()


def label(image, text, size):
    draw = ImageDraw.Draw(image)
    face = font(size)
    box = draw.textbbox((0, 0), text, font=face)
    draw.rectangle((0, 0, box[2] + size, box[3] + size // 2), fill=(0, 0, 0))
    draw.text((size // 2, 0), text, font=face, fill=(255, 255, 255))
    return image


def beside(left, right):
    sheet = Image.new("RGB", (left.width + GAP + right.width, left.height), (255, 0, 255))
    sheet.paste(left, (0, 0))
    sheet.paste(right, (left.width + GAP, 0))
    return sheet


def save(image, path, quality=90):
    image.save(path, quality=quality, subsampling=0)
    print(path, image.size, path.stat().st_size // 1024, "KiB")


def distance(folder, size):
    return Image.open(folder / "noon-distance.png").convert("L").resize(size, Image.NEAREST)


def in_range(map_, low, high):
    return map_.point(lambda v: 255 if low <= v < high else 0)


def best_window(mask, width, height):
    """The window with the most set pixels of the mask, searched in steps of 80 pixels."""
    best = (-1, 0, 0)
    small = mask.resize((mask.width // 16, mask.height // 16), Image.BOX)
    data = small.load()
    w, h = width // 16, height // 16
    for top in range(0, small.height - h + 1, 5):
        for left in range(0, small.width - w + 1, 5):
            total = sum(data[x, y] for x in range(left, left + w) for y in range(top, top + h))
            if total > best[0]:
                best = (total, left * 16, top * 16)
    return best[1], best[2]


def stills(out, results, views):
    for view in views:
        folder = out / f"step1-{view}"
        for light in ("noon", "low"):
            pictures = [Image.open(folder / side / f"base-{light}.png").convert("RGB") for side, _ in SIDES]
            small = [
                label(p.resize((1280, 720), Image.LANCZOS), f"{view}, {light}: {name}", 28)
                for p, (_, name) in zip(pictures, SIDES)
            ]
            save(beside(*small), results / f"{view}-{light}-sheet.jpg")
        size = pictures[0].size
        map_ = distance(folder / "today", size)
        mask = in_range(map_, NEAR, FAR)
        share = sum(mask.histogram()[255:]) / (size[0] * size[1])
        left, top = best_window(mask, 1280, 1440)
        box = (left, top, left + 1280, top + 1440)
        print(f"{view}: {share:.0%} of the picture is 500 m to 3 km away; crop at {box}")
        for light in ("noon", "low"):
            crops = [
                label(Image.open(folder / side / f"base-{light}.png").convert("RGB").crop(box), f"{view}, {light}, full size: {name}", 28)
                for side, name in SIDES
            ]
            save(beside(*crops), results / f"{view}-{light}-crop.jpg", 92)
        # Where the two differ, over the distance: red past 500 m, blue nearer, sky black.
        noon = [Image.open(folder / side / "base-noon.png").convert("L") for side, _ in SIDES]
        change = ImageChops.difference(*noon).point(lambda v: min(255, v * 6))
        zero = Image.new("L", size)
        far = in_range(map_, NEAR, 255)
        near = in_range(map_, 0, NEAR)
        diff = Image.merge(
            "RGB",
            (ImageChops.multiply(change, far), zero, ImageChops.multiply(change, near)),
        )
        edge = ImageChops.difference(far, ImageChops.offset(far, 0, 3))
        edge = ImageChops.multiply(edge, in_range(map_, 0, 255))
        diff.paste((0, 255, 0), (0, 0), edge)
        diff = label(diff.resize((1280, 720), Image.LANCZOS), f"{view}: difference x6 (blue nearer 500 m, red past it, green = the 500 m line)", 22)
        save(diff, results / f"{view}-noon-difference.jpg", 88)
        # The mean difference by distance, in grey levels.
        raw = ImageChops.difference(*noon)
        for name, low, high in (("0-400 m", 0, 20), ("500 m-1 km", 25, 50), ("1-3 km", 50, 150), ("3 km+", 150, 255), ("sky", 255, 256)):
            m = in_range(map_, low, high)
            n = m.histogram()[255]
            if n:
                h = raw.histogram(mask=m)
                mean = sum(i * c for i, c in enumerate(h)) / n
                print(f"{view}: {name}: {n / (size[0] * size[1]):.1%} of pixels, mean luma difference {mean:.2f} of 255")


def clip(out, results, view):
    folder = out / f"step1-{view}"
    frames = [folder / side / "base-approach" for side, _ in SIDES]
    count = min(len(list(f.glob("*.png"))) for f in frames)
    for name, mode in (("middle-full-size", "crop"), ("whole-frame", "scale")):
        work = folder / f"joined-{name}"
        work.mkdir(exist_ok=True)
        for n in range(count):
            pictures = [Image.open(f / f"{n:04}.png").convert("RGB") for f in frames]
            if mode == "crop":
                pictures = [p.crop((640, 0, 1920, 1440)) for p in pictures]
            else:
                pictures = [p.resize((1280, 720), Image.LANCZOS) for p in pictures]
            pictures = [label(p, f"{title}  {n / 30:4.1f} s", 28) for p, (_, title) in zip(pictures, SIDES)]
            joined = Image.new("RGB", (2560, pictures[0].height), (255, 0, 255))
            joined.paste(pictures[0], (0, 0))
            joined.paste(pictures[1], (1280, 0))
            joined.paste((255, 0, 255), (1276, 0, 1284, joined.height))
            joined.save(work / f"{n:04}.png", compress_level=1)
        target = results / f"{view}-approach-{name}.mp4"
        subprocess.run(
            ["ffmpeg", "-y", "-loglevel", "error", "-framerate", "30", "-i", str(work / "%04d.png"),
             "-c:v", "libx264", "-preset", "slow", "-crf", "18", "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(target)],
            check=True,
        )
        print(target, count, "frames", target.stat().st_size // (1024 * 1024), "MiB")


if __name__ == "__main__":
    command, out, results, *views = sys.argv[1:]
    out, results = pathlib.Path(out), pathlib.Path(results)
    results.mkdir(parents=True, exist_ok=True)
    if command == "stills":
        stills(out, results, views)
    else:
        clip(out, results, views[0])
