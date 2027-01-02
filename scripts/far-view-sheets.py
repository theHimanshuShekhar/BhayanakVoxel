"""Sheets, crops and clips of the #790 step-1 pictures (throwaway).

usage: python scripts/far-view-sheets.py stills OUT RESULTS VIEW...
       python scripts/far-view-sheets.py hill-stills OUT RESULTS VIEW...     (drawn with --at-hill)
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
KEPT_NEAR, KEPT_FAR = 400 // 20, 255  # what --at-hill compares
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


def still_folder(folder, side):
    full = folder / side
    if (full / "base-noon.png").exists():
        return full
    print(f"{folder.name} {side}: the view was NOT fully loaded")
    return folder / f"{side}-NOT-FULL"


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


def dimmed(picture, map_):
    """The picture with ground nearer than 400 m dimmed: it was left coarse on both sides on purpose
    and is not compared. Sky stays as it is."""
    outside = ImageChops.lighter(in_range(map_, 0, KEPT_NEAR), in_range(map_, KEPT_FAR, 255))
    return Image.composite(picture.point(lambda v: v * 2 // 5), picture, outside)


def rows_of(mask):
    """The first and last row of which at least a twentieth is set."""
    column = mask.resize((1, mask.height), Image.BOX).load()
    rows = [y for y in range(mask.height) if column[0, y] >= 13]
    return (rows[0], rows[-1] + 1) if rows else (0, mask.height)


def stills(out, results, views, hill):
    for view in views:
        folder = out / f"step1-{view}"
        folders = [still_folder(folder, side) for side, _ in SIDES]
        maps = None
        for light in ("noon", "low"):
            pictures = [Image.open(f / f"base-{light}.png").convert("RGB") for f in folders]
            size = pictures[0].size
            maps = maps or [distance(f, size) for f in folders]
            if hill:
                pictures = [dimmed(p, maps[0]) for p in pictures]
            wide = size[0] > 1280
            small = [
                label(p.resize((1280, 720), Image.LANCZOS) if wide else p.copy(), f"{view}, {light}: {name}", 28 if wide else 20)
                for p, (_, name) in zip(pictures, SIDES)
            ]
            save(beside(*small), results / f"{view}-{light}-sheet.jpg")
            if hill:
                top, bottom = rows_of(in_range(maps[0], KEPT_NEAR, KEPT_FAR))
                left = max(0, (size[0] - 1280) // 2)
                box = (left, top, min(size[0], left + 1280), bottom)
            else:
                mask = in_range(maps[0], NEAR, FAR)
                left, top = best_window(mask, 1280, 1440)
                box = (left, top, left + 1280, top + 1440)
            crops = [
                label(p.crop(box), f"{view}, {light}, full size: {name}", 20)
                for p, (_, name) in zip(pictures, SIDES)
            ]
            save(beside(*crops), results / f"{view}-{light}-crop.jpg", 92)
        map_ = maps[0]
        print(f"{view}: crop at {box}")
        # Where the two differ, over the distance: red past 500 m, blue nearer, sky black.
        noon = [Image.open(f / "base-noon.png").convert("L") for f in folders]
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
        shown = diff.resize((1280, 720), Image.LANCZOS) if size[0] > 1280 else diff
        diff = label(shown, f"{view}: difference x6 (blue nearer 500 m, red past it, green = 500 m)", 18 if size[0] > 1280 else 12)
        save(diff, results / f"{view}-noon-difference.jpg", 88)
        # The mean difference by distance, in grey levels, and how much of the two maps differs.
        raw = ImageChops.difference(*noon)
        for name, low, high in (("0-400 m", 0, 20), ("400-500 m", 20, 25), ("500 m-1 km", 25, 50), ("1-2 km", 50, 100), ("2-4 km", 100, 200), ("4 km+", 200, 255), ("sky", 255, 256)):
            m = in_range(map_, low, high)
            n = m.histogram()[255]
            if n:
                h = raw.histogram(mask=m)
                mean = sum(i * c for i, c in enumerate(h)) / n
                print(f"{view}: {name}: {n / (size[0] * size[1]):.1%} of pixels, mean luma difference {mean:.2f} of 255")


def clip(out, results, view):
    """The two clips side by side: the frames at their own size, and for a wide frame also its middle."""
    folder = out / f"step1-{view}"
    frames = []
    for side, _ in SIDES:
        side_folder = still_folder(folder, side)
        clip_folder = side_folder / "base-approach"
        if not clip_folder.is_dir():
            clip_folder = side_folder / "base-approach-NOT-FULL"
            print(f"{view} {side}: NOT every frame was fully loaded")
        frames.append(clip_folder)
    count = min(len(list(f.glob("*.png"))) for f in frames)
    wide = Image.open(frames[0] / "0000.png").width > 1280
    for name, mode in (("middle-full-size", "crop"), ("whole-frame", "scale")) if wide else (("full-size", "whole"),):
        work = folder / f"joined-{name}"
        work.mkdir(exist_ok=True)
        for n in range(count):
            pictures = [Image.open(f / f"{n:04}.png").convert("RGB") for f in frames]
            if mode == "crop":
                pictures = [p.crop((640, 0, 1920, 1440)) for p in pictures]
            elif mode == "scale":
                pictures = [p.resize((1280, 720), Image.LANCZOS) for p in pictures]
            pictures = [label(p, f"{title}  {n / 30:4.1f} s", 28) for p, (_, title) in zip(pictures, SIDES)]
            joined = beside(*pictures)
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
    if command in ("stills", "hill-stills"):
        stills(out, results, views, command == "hill-stills")
    else:
        clip(out, results, views[0])
